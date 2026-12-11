mod common;
use common::*;
use index_server::{
    search::SearchJson,
    testing::{test_key, Fixture},
};

async fn query(s: &index_server::RunningServer, params: &str) -> SearchJson {
    let r = reqwest::get(url(s, &format!("/v1/search?{params}")))
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    r.json().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn hall_browse_and_long_token_title_semantics() {
    let d = tempfile::tempdir().unwrap();
    let long = "x".repeat(45);
    let mut audio = record("audio", 1, "sound");
    audio.mediatype = "audio".into();
    let mut f = Fixture::create(
        d.path(),
        test_key(5),
        CS,
        1000,
        live(vec![audio, record("old", 2, &long)]),
    )
    .unwrap();
    f.append_delta(live(vec![record("new", 3, "new title")]))
        .unwrap();
    let s = serve(&f).await;
    assert!(s.state().edition().ranked.is_none());
    assert_eq!(query(&s, "type=texts").await.total, 0);
    for suffix in ["", "&type=texts"] {
        let j = query(&s, &format!("q={long}{suffix}")).await;
        assert!(!j.ranked);
        assert_eq!(j.total, 1, "cold title scan must still run");
    }
    s.shutdown().await.unwrap();
    let s = serve_search(d.path(), f.public_key(), search_cfg()).await;
    wait_ranked(&s, 2).await;
    let j = query(&s, "type=texts&limit=1").await;
    assert!(!j.ranked);
    assert_eq!(j.total, 2);
    assert_eq!(
        j.counts,
        std::collections::BTreeMap::from([("texts".into(), 2)])
    );
    assert_eq!(j.search_sequence, Some(2));
    assert_eq!(j.records[0].identifier, "new");
    assert_eq!(
        query(&s, "type=texts&offset=1&limit=1").await.records[0].identifier,
        "old"
    );
    let deep = query(&s, "type=texts&offset=10001").await;
    assert!(deep.records.is_empty());
    assert_eq!(deep.total, 2);
    assert_eq!(deep.truncated.as_deref(), Some("depth"));
    for params in ["", "type=all", "type=", "q=!!!"] {
        assert_eq!(query(&s, params).await.total, 0);
    }
    assert_eq!(query(&s, "q=!!!&type=texts").await.total, 2);
    for suffix in ["", "&type=texts"] {
        let j = query(&s, &format!("q={long}{suffix}")).await;
        assert!(j.ranked);
        assert_eq!(j.total, 0, "analyzer-dropped token must not browse");
    }
    assert_eq!(
        query(&s, "q=old&type=texts").await.exact.as_deref(),
        Some("identifier")
    );
    s.shutdown().await.unwrap();
}
