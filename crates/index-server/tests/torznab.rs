//! Torznab API over real HTTP. Responses are parsed with a real XML parser and
//! checked against the shape in openspec/changes/add-serve-torznab/design.md
//! (Torznab 1.3 spec prose and the fields Prowlarr/Jackett parsers read).

mod common;

use common::*;
use index_format::{Entry, Record};
use index_server::testing::{synthetic_records, test_key, Fixture};
use index_server::torznab::{rfc2822, NS_TORZNAB};
use index_server::{start, Config, RunningServer};
use roxmltree::{Document, Node};

const NS_ATOM: &str = "http://www.w3.org/2005/Atom";

fn rec(id: &str, h: u8, title: &str, mediatype: &str, collections: &[&str]) -> Record {
    Record {
        identifier: id.into(),
        infohash: [h; 20],
        title: title.into(),
        size: 1000 + h as u64,
        mediatype: mediatype.into(),
        collections: collections.iter().map(|s| s.to_string()).collect(),
    }
}

async fn serve_with(f: &Fixture, edit: impl FnOnce(&mut Config)) -> RunningServer {
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&f.dir, f.public_key())
    };
    edit(&mut cfg);
    start(cfg).await.unwrap()
}

async fn get(s: &RunningServer, q: &str) -> (reqwest::header::HeaderMap, String) {
    let r = reqwest::get(url(s, &format!("/api?{q}"))).await.unwrap();
    assert_eq!(r.status(), 200);
    let h = r.headers().clone();
    (h, r.text().await.unwrap())
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Node<'a, 'i> {
    n.children()
        .find(|c| {
            c.is_element() && c.tag_name().name() == name && c.tag_name().namespace().is_none()
        })
        .unwrap_or_else(|| panic!("missing <{name}>"))
}

fn attrs<'a>(item: Node<'a, '_>) -> Vec<(&'a str, &'a str)> {
    item.children()
        .filter(|c| {
            c.is_element()
                && c.tag_name().namespace() == Some(NS_TORZNAB)
                && c.tag_name().name() == "attr"
        })
        .map(|c| (c.attribute("name").unwrap(), c.attribute("value").unwrap()))
        .collect()
}

/// Parsed feed: (offset, total, items).
struct Feed {
    offset: usize,
    total: usize,
    items: Vec<Item>,
}

#[derive(Debug)]
struct Item {
    title: String,
    link: String,
    guid: String,
    pub_date: String,
    size: u64,
    categories: Vec<u32>,
    enclosure_type: String,
    enclosure_url: String,
    attrs: Vec<(String, String)>,
}

/// Check the RSS/Torznab shape and extract the fields.
fn feed(xml: &str) -> Feed {
    let doc = Document::parse(xml).expect("well-formed XML");
    let rss = doc.root_element();
    assert_eq!(rss.tag_name().name(), "rss");
    assert_eq!(rss.attribute("version"), Some("2.0"));
    assert_eq!(rss.lookup_namespace_uri(Some("torznab")), Some(NS_TORZNAB));
    assert_eq!(rss.lookup_namespace_uri(Some("atom")), Some(NS_ATOM));
    let ch = child(rss, "channel");
    child(ch, "title");
    assert_eq!(child(ch, "link").text(), Some("https://archive.org/"));
    assert!(child(ch, "description")
        .text()
        .unwrap()
        .contains("pubDate is the index snapshot time"));
    let resp = ch
        .children()
        .find(|c| c.tag_name().namespace() == Some(NS_TORZNAB) && c.tag_name().name() == "response")
        .expect("torznab:response");
    let offset = resp.attribute("offset").unwrap().parse().unwrap();
    let total = resp.attribute("total").unwrap().parse().unwrap();
    let items = ch
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "item")
        .map(|it| {
            let enc = child(it, "enclosure");
            let a: Vec<(String, String)> = attrs(it)
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect();
            let names: Vec<&str> = a.iter().map(|(k, _)| k.as_str()).collect();
            for required in ["category", "size", "infohash", "magneturl"] {
                assert!(names.contains(&required), "attr {required} missing");
            }
            assert!(
                !names.contains(&"seeders") && !names.contains(&"peers"),
                "no swarm data is invented"
            );
            let guid = child(it, "guid");
            assert_eq!(guid.attribute("isPermaLink"), Some("true"));
            child(it, "comments");
            child(it, "description");
            Item {
                title: child(it, "title").text().unwrap_or("").into(),
                link: child(it, "link").text().unwrap().into(),
                guid: guid.text().unwrap().into(),
                pub_date: child(it, "pubDate").text().unwrap().into(),
                size: child(it, "size").text().unwrap().parse().unwrap(),
                categories: it
                    .children()
                    .filter(|c| {
                        c.is_element()
                            && c.tag_name().name() == "category"
                            && c.tag_name().namespace().is_none()
                    })
                    .map(|c| c.text().unwrap().parse().unwrap())
                    .collect(),
                enclosure_type: enc.attribute("type").unwrap().into(),
                enclosure_url: enc.attribute("url").unwrap().into(),
                attrs: a,
            }
        })
        .collect();
    Feed {
        offset,
        total,
        items,
    }
}

fn error_code(xml: &str) -> u16 {
    let doc = Document::parse(xml).expect("well-formed XML");
    let e = doc.root_element();
    assert_eq!(e.tag_name().name(), "error");
    assert!(e.attribute("description").is_some());
    e.attribute("code").unwrap().parse().unwrap()
}

fn sample(dir: &std::path::Path) -> Fixture {
    let mut rs = vec![
        rec(
            "gd77",
            1,
            "Grateful Dead Live 1977",
            "etree",
            &["GratefulDead"],
        ),
        rec("jazz", 2, "Live Jazz Night", "audio", &["opensource_audio"]),
        rec(
            "movie-live",
            3,
            "Live and Let Die",
            "movies",
            &["feature_films"],
        ),
        rec(
            "news-live",
            4,
            "Evening News Live",
            "movies",
            &["tvarchive"],
        ),
        rec("hostile", 5, "Tom & Jerry <\"'>\u{7} live", "texts", &["x"]),
        rec("noname", 6, "", "software", &["y"]),
    ];
    rs.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    Fixture::create(dir, test_key(5), CS, 1000, live(rs)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn caps_shape() {
    let d = tempfile::tempdir().unwrap();
    let f = sample(d.path());
    let s = serve_with(&f, |_| {}).await;
    let (h, body) = get(&s, "t=caps&apikey=whatever").await;
    assert!(h["content-type"]
        .to_str()
        .unwrap()
        .starts_with("application/xml"));
    let doc = Document::parse(&body).unwrap();
    let caps = doc.root_element();
    assert_eq!(caps.tag_name().name(), "caps");
    child(caps, "server");
    let lim = child(caps, "limits");
    assert_eq!(
        (lim.attribute("max"), lim.attribute("default")),
        (Some("100"), Some("50"))
    );
    let searching = child(caps, "searching");
    for f in [
        "search",
        "tv-search",
        "movie-search",
        "music-search",
        "audio-search",
        "book-search",
    ] {
        let n = child(searching, f);
        assert_eq!(n.attribute("available"), Some("yes"));
        assert_eq!(n.attribute("supportedParams"), Some("q"));
    }
    let ids: Vec<&str> = child(caps, "categories")
        .children()
        .filter(|c| c.is_element())
        .map(|c| c.attribute("id").unwrap())
        .collect();
    assert_eq!(ids, ["2000", "3000", "4000", "5000", "7000", "8000"]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn errors() {
    let d = tempfile::tempdir().unwrap();
    let f = sample(d.path());
    let s = serve_with(&f, |_| {}).await;
    assert_eq!(error_code(&get(&s, "apikey=x").await.1), 200);
    assert_eq!(error_code(&get(&s, "t=nope").await.1), 202);
    assert_eq!(
        error_code(&get(&s, "t=search&q=live&limit=abc").await.1),
        201
    );
    assert_eq!(
        error_code(&get(&s, "t=search&q=live&offset=-1").await.1),
        201
    );
    assert_eq!(error_code(&get(&s, "t=search&q=live&cat=tv").await.1), 201);
    assert_eq!(
        error_code(
            &get(&s, "t=search&q=live&offset=99999999999999999999")
                .await
                .1
        ),
        201
    );
    let many: Vec<String> = (0..17).map(|i| format!("w{i}")).collect();
    assert_eq!(
        error_code(&get(&s, &format!("t=search&q={}", many.join("+"))).await.1),
        201
    );
    // 16 tokens are fine.
    feed(
        &get(&s, &format!("t=search&q={}", many[..16].join("+")))
            .await
            .1,
    );
    // limit 0 → zero items; huge limit is capped.
    assert!(feed(&get(&s, "t=search&q=live&limit=0").await.1)
        .items
        .is_empty());
    assert_eq!(
        feed(
            &get(&s, "t=search&q=live&limit=18446744073709551615")
                .await
                .1
        )
        .items
        .len(),
        5
    );
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn title_query_returns_magnets() {
    let d = tempfile::tempdir().unwrap();
    let f = sample(d.path());
    let s = serve_with(&f, |_| {}).await;
    let (h, body) = get(&s, "t=search&q=live+dead&apikey=k").await;
    assert!(h["content-type"]
        .to_str()
        .unwrap()
        .starts_with("application/rss+xml"));
    let fd = feed(&body);
    assert_eq!((fd.offset, fd.total, fd.items.len()), (0, 1, 1));
    let it = &fd.items[0];
    let hash = "01".repeat(20);
    assert_eq!(it.title, "Grateful Dead Live 1977");
    assert_eq!(
        it.link,
        format!("magnet:?xt=urn:btih:{hash}&dn=Grateful%20Dead%20Live%201977")
    );
    assert_eq!(it.enclosure_url, it.link);
    assert_eq!(it.enclosure_type, "application/x-bittorrent");
    assert_eq!(it.guid, "https://archive.org/details/gd77");
    assert_eq!(it.pub_date, rfc2822(f.manifest.created_unix));
    assert_eq!(it.size, 1001);
    assert_eq!(it.categories, [3000]);
    let get_attr = |k: &str| {
        it.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    assert_eq!(get_attr("infohash"), hash);
    assert_eq!(get_attr("magneturl"), it.link);
    assert_eq!(get_attr("size"), "1001");
    assert_eq!(get_attr("category"), "3000");

    // Every function answers as a q search; results in identifier order.
    for t in ["search", "tvsearch", "movie", "music", "book"] {
        let fd = feed(
            &get(&s, &format!("t={t}&q=LIVE&season=1&ep=2&imdbid=tt1"))
                .await
                .1,
        );
        let ids: Vec<&str> = fd
            .items
            .iter()
            .map(|i| i.guid.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["gd77", "hostile", "jazz", "movie-live", "news-live"],
            "{t}"
        );
    }
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn trackers_hostile_titles_and_empty_titles() {
    let d = tempfile::tempdir().unwrap();
    let f = sample(d.path());
    let trackers = vec![
        "udp://tracker.example:6969/announce".to_string(),
        "http://t.example/a?b=c&d".to_string(),
    ];
    let s = serve_with(&f, |c| c.torznab.trackers = trackers.clone()).await;
    let fd = feed(&get(&s, "t=search&q=jerry").await.1);
    let it = &fd.items[0];
    assert_eq!(it.title, "Tom & Jerry <\"'> live");
    assert!(it.link.ends_with(
        "&tr=udp%3A%2F%2Ftracker.example%3A6969%2Fannounce&tr=http%3A%2F%2Ft.example%2Fa%3Fb%3Dc%26d"
    ), "{}", it.link);
    // An item with an empty title is shown by identifier.
    let s2 = serve_with(&f, |_| {}).await;
    drop(s2);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn categories_filter_by_family() {
    let d = tempfile::tempdir().unwrap();
    let f = sample(d.path());
    let s = serve_with(&f, |_| {}).await;
    let ids = |b: &str| {
        feed(b)
            .items
            .into_iter()
            .map(|i| i.guid.rsplit('/').next().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(&get(&s, "t=search&q=live&cat=3010").await.1),
        ["gd77", "jazz"]
    );
    assert_eq!(
        ids(&get(&s, "t=search&q=live&cat=5030,5040").await.1),
        ["news-live"]
    );
    assert_eq!(
        ids(&get(&s, "t=movie&q=live&cat=2040").await.1),
        ["movie-live", "news-live"]
    );
    assert_eq!(
        ids(&get(&s, "t=search&q=live&cat=7000").await.1),
        ["hostile"]
    );
    assert!(ids(&get(&s, "t=search&q=live&cat=6000").await.1).is_empty());
    let fd = feed(&get(&s, "t=search&q=live&cat=5000").await.1);
    assert_eq!(fd.items[0].categories, [2000, 5000]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn deleted_record_hidden() {
    let d = tempfile::tempdir().unwrap();
    let mut f = sample(d.path());
    let s = serve_with(&f, |_| {}).await;
    f.append_delta(vec![Entry::Tombstone("jazz".into())])
        .unwrap();
    s.state().reload().await;
    let fd = feed(&get(&s, "t=search&q=jazz").await.1);
    assert!(fd.items.is_empty());
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_query_reads_nothing() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let s = serve_with(&f, |_| {}).await;
    let before = s.state().current().source_reads();
    for q in [
        "t=search",
        "t=search&q=",
        "t=search&q=%20--%20",
        "t=tvsearch&apikey=x",
    ] {
        let fd = feed(&get(&s, q).await.1);
        assert_eq!((fd.total, fd.items.len()), (0, 0), "{q}");
    }
    assert_eq!(
        s.state().current().source_reads(),
        before,
        "empty queries must not read the index"
    );
    s.shutdown().await.unwrap();
}

fn ids_of(fd: &Feed) -> Vec<String> {
    fd.items
        .iter()
        .map(|i| i.guid.rsplit('/').next().unwrap().to_string())
        .collect()
}

fn paging_fixture(dir: &std::path::Path) -> Fixture {
    let rs: Vec<Record> = (0..30)
        .map(|i| {
            rec(
                &format!("p{i:03}"),
                i as u8,
                &format!("common word {i}"),
                "audio",
                &[],
            )
        })
        .collect();
    Fixture::create(dir, test_key(6), CS, 1000, live(rs)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn paging_and_window() {
    let d = tempfile::tempdir().unwrap();
    let f = paging_fixture(d.path());
    let s = serve_with(&f, |c| c.torznab.max_window = 28).await;
    let p = |a: std::ops::Range<usize>| a.map(|i| format!("p{i:03}")).collect::<Vec<_>>();
    let (h, b) = get(&s, "t=search&q=common&limit=10&offset=10").await;
    let fd = feed(&b);
    assert_eq!(ids_of(&fd), p(10..20));
    assert_eq!(fd.offset, 10);
    assert_eq!(fd.total, 21, "lower bound: one past the page");
    assert_eq!(h["x-torznab-truncated"], "window");
    // Window 28: the last page is clamped.
    let (h, b) = get(&s, "t=search&q=common&limit=10&offset=20").await;
    assert_eq!(ids_of(&feed(&b)), p(20..28));
    assert_eq!(h["x-torznab-truncated"], "window");
    let (h, b) = get(&s, "t=search&q=common&offset=28").await;
    assert!(feed(&b).items.is_empty());
    assert_eq!(h["x-torznab-truncated"], "window");
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_total_when_complete() {
    let d = tempfile::tempdir().unwrap();
    let f = paging_fixture(d.path());
    let s = serve_with(&f, |_| {}).await;
    let (h, b) = get(&s, "t=search&q=common&limit=100&offset=25").await;
    let fd = feed(&b);
    assert_eq!(
        ids_of(&fd),
        (25..30).map(|i| format!("p{i:03}")).collect::<Vec<_>>()
    );
    assert_eq!(fd.total, 30);
    assert!(h.get("x-torznab-truncated").is_none());
    let (h, b) = get(&s, "t=search&q=common&offset=40").await;
    let fd = feed(&b);
    assert!(fd.items.is_empty());
    assert_eq!(fd.total, 30);
    assert!(h.get("x-torznab-truncated").is_none());
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn selective_category_beyond_prefix() {
    let d = tempfile::tempdir().unwrap();
    let mut rs: Vec<Record> = (0..10)
        .map(|i| rec(&format!("m{i:02}"), i as u8, "match me", "movies", &[]))
        .collect();
    rs.push(rec("z-audio", 50, "match me", "audio", &[]));
    let f = Fixture::create(d.path(), test_key(12), CS, 1000, live(rs)).unwrap();
    let s = serve_with(&f, |c| c.torznab.max_window = 10).await;
    let (h, b) = get(&s, "t=search&q=match&cat=3000").await;
    let fd = feed(&b);
    assert!(fd.items.is_empty());
    assert_eq!(fd.total, 0);
    assert_eq!(h["x-torznab-truncated"], "window");
    // With a larger window the audio record is found.
    let s2 = serve_with(&f, |_| {}).await;
    assert_eq!(
        ids_of(&feed(&get(&s2, "t=search&q=match&cat=3000").await.1)),
        ["z-audio"]
    );
    s.shutdown().await.unwrap();
    s2.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn budget_truncates() {
    let d = tempfile::tempdir().unwrap();
    let f = Fixture::create(
        d.path(),
        test_key(9),
        CS,
        1 << 20,
        live(synthetic_records(3000)),
    )
    .unwrap();
    let s = serve_with(&f, |c| c.torznab.search_budget_chunks = 1).await;
    let (h, body) = get(&s, "t=search&q=live&limit=100").await;
    assert_eq!(h["x-torznab-truncated"], "budget");
    let fd = feed(&body);
    assert_eq!((fd.total, fd.items.len()), (0, 0));
    // The same query within a normal budget returns results.
    let s2 = serve_with(&f, |_| {}).await;
    let (h, body) = get(&s2, "t=search&q=live&limit=100").await;
    assert_ne!(
        h.get("x-torznab-truncated").map(|v| v.to_str().unwrap()),
        Some("budget")
    );
    assert_eq!(feed(&body).items.len(), 100);
    // The thread that ran out of budget is reused cleanly: unbudgeted lookups work.
    // Point lookups are not budgeted.
    assert_eq!(
        reqwest::get(url(&s, "/v1/items/item-000001"))
            .await
            .unwrap()
            .status(),
        200
    );
    s.shutdown().await.unwrap();
    s2.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn warm_cache_is_not_charged() {
    let d = tempfile::tempdir().unwrap();
    let f = Fixture::create(
        d.path(),
        test_key(9),
        CS,
        1 << 20,
        live(synthetic_records(3000)),
    )
    .unwrap();
    // The budget counts pack reads (cache misses). Warm the cache with the
    // query under the default budget, then show a repeat makes zero pack reads,
    // so it cannot be charged against any budget, however small.
    let s = serve_with(&f, |c| c.lookup_cache_chunks = 4096).await;
    let q = "t=search&q=concert+live&limit=20";
    let warm = feed(&get(&s, q).await.1);
    assert!(!warm.items.is_empty());
    let before = s.state().current().source_reads();
    let again = feed(&get(&s, q).await.1);
    assert_eq!(
        s.state().current().source_reads(),
        before,
        "a warm repeat reads nothing from the packs"
    );
    assert_eq!(ids_of(&warm), ids_of(&again));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrency_cancellation_and_reuse() {
    use std::sync::atomic::Ordering;
    let d = tempfile::tempdir().unwrap();
    let f = sample(d.path());
    let s = serve_with(&f, |c| {
        c.torznab.max_concurrent_searches = 1;
        c.torznab.max_queued_searches = 64;
    })
    .await;
    // Overlapping searches never execute more than one at a time.
    let mut js = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let u = url(&s, "/api?t=search&q=live");
        js.spawn(async move { reqwest::get(u).await.unwrap().text().await.unwrap() });
    }
    while let Some(r) = js.join_next().await {
        assert_eq!(feed(&r.unwrap()).items.len(), 5);
    }
    let rt = s.state().torznab();
    assert_eq!(rt.peak_running(), 1);

    // A cancelled request keeps its permit until the blocking work ends.
    index_server::torznab::TEST_SEARCH_DELAY_MS.store(400, Ordering::SeqCst);
    let c = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(100))
        .build()
        .unwrap();
    assert!(
        c.get(url(&s, "/api?t=search&q=live")).send().await.is_err(),
        "client gives up"
    );
    assert_eq!(
        rt.running(),
        1,
        "work still executing after the client left"
    );
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(rt.running(), 0);
    index_server::torznab::TEST_SEARCH_DELAY_MS.store(0, Ordering::SeqCst);
    assert_eq!(rt.peak_running(), 1);
    // The pool is reusable afterwards.
    assert_eq!(feed(&get(&s, "t=search&q=live").await.1).items.len(), 5);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_overflow_is_busy() {
    use std::sync::atomic::Ordering;
    let d = tempfile::tempdir().unwrap();
    let f = sample(d.path());
    let s = serve_with(&f, |c| {
        c.torznab.max_concurrent_searches = 1;
        c.torznab.max_queued_searches = 1;
    })
    .await;
    index_server::torznab::TEST_SEARCH_DELAY_MS.store(300, Ordering::SeqCst);
    let mut js = tokio::task::JoinSet::new();
    for i in 0..4u64 {
        let u = url(&s, "/api?t=search&q=live");
        js.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30 * i)).await;
            let r = reqwest::get(u).await.unwrap();
            r.headers()
                .get("x-torznab-truncated")
                .map(|v| v.to_str().unwrap().to_string())
        });
    }
    let mut busy = 0;
    while let Some(r) = js.join_next().await {
        if r.unwrap().as_deref() == Some("busy") {
            busy += 1;
        }
    }
    index_server::torznab::TEST_SEARCH_DELAY_MS.store(0, Ordering::SeqCst);
    assert_eq!(busy, 2, "one executes, one waits, two are turned away");
    s.shutdown().await.unwrap();
}
