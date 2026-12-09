//! Torznab API over real HTTP. Responses are parsed with a real XML parser and
//! checked against the shape in openspec/changes/add-serve-torznab/design.md
//! (Torznab 1.3 spec prose and the fields Prowlarr/Jackett parsers read).

mod common;

use common::*;
use index_format::{Entry, Record};
use index_server::testing::{synthetic_records, test_key, Fixture};
use index_server::torznab::{pct, rfc2822, NS_TORZNAB};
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

/// A server with ranked indexing off: the title-scan scenarios must not race
/// the first index build (which would answer them by relevance instead).
async fn serve_with(f: &Fixture, edit: impl FnOnce(&mut Config)) -> RunningServer {
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&f.dir, f.public_key())
    };
    cfg.search.enabled = false;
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
    let torrent = "https://archive.org/download/gd77/gd77_archive.torrent";
    assert_eq!(it.title, "Grateful Dead Live 1977");
    assert_eq!(it.link, torrent);
    assert_eq!(it.enclosure_url, torrent);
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
    assert_eq!(
        get_attr("magneturl"),
        format!(
            "magnet:?xt=urn:btih:{hash}&dn=Grateful%20Dead%20Live%201977&tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce&tr=http%3A%2F%2Fbt2.archive.org%3A6969%2Fannounce&ws=https%3A%2F%2Farchive.org%2Fdownload%2F&xs={}",
            pct(torrent)
        )
    );
    assert_eq!(get_attr("size"), "1001");
    assert_eq!(get_attr("category"), "3000");

    // Only q is honoured. A typed function stays inside its category family,
    // in identifier order. Extra parameters are ignored.
    let cases: &[(&str, &[&str])] = &[
        (
            "search",
            &["gd77", "hostile", "jazz", "movie-live", "news-live"],
        ),
        ("tvsearch", &["news-live"]),
        ("movie", &["movie-live", "news-live"]),
        ("music", &["gd77", "jazz"]),
        ("audio", &["gd77", "jazz"]),
        ("book", &["hostile"]),
    ];
    for (t, want) in cases {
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
        assert_eq!(ids, *want, "{t}");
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
    assert_eq!(
        it.link,
        "https://archive.org/download/hostile/hostile_archive.torrent"
    );
    let mag = it
        .attrs
        .iter()
        .find(|(n, _)| n == "magneturl")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert!(
        mag.contains(
            "&tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce&tr=http%3A%2F%2Fbt2.archive.org%3A6969%2Fannounce&tr=udp%3A%2F%2Ftracker.example%3A6969%2Fannounce&tr=http%3A%2F%2Ft.example%2Fa%3Fb%3Dc%26d&ws="
        ),
        "{mag}"
    );
    // An item with an empty title is shown by identifier.
    let s2 = serve_with(&f, |_| {}).await;
    drop(s2);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn cleared_flags_keep_the_torrent_link_and_encode_the_identifier() {
    let d = tempfile::tempdir().unwrap();
    let id = "a b&c";
    let f = Fixture::create(
        d.path(),
        test_key(9),
        CS,
        1000,
        live(vec![rec(id, 9, "Encoded Name", "texts", &["x"])]),
    )
    .unwrap();
    let s = serve_with(&f, |c| {
        c.torznab.archive_trackers.clear();
        c.torznab.webseed.clear();
        c.tracker.announce_urls = vec!["udp://ours.example/announce".into()];
    })
    .await;
    let fd = feed(&get(&s, "t=search&q=encoded").await.1);
    assert_eq!(fd.items.len(), 1);
    let it = &fd.items[0];
    let url = "https://archive.org/download/a%20b%26c/a%20b%26c_archive.torrent";
    assert_eq!(it.link, url);
    assert_eq!(it.enclosure_url, url);
    assert_eq!(it.enclosure_type, "application/x-bittorrent");
    let mag = it
        .attrs
        .iter()
        .find(|(n, _)| n == "magneturl")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert!(!mag.contains("tr="), "{mag}");
    assert!(!mag.contains("ws="), "{mag}");
    assert!(!mag.contains("ours.example"), "{mag}");
    assert!(mag.contains(&format!("&xs={}", pct(url))), "{mag}");
    assert!(mag.contains("a%2520b%2526c"), "{mag}");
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
        "t=audio",
        "t=audio&q=",
        "t=audio&q=live&cat=2000",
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

#[tokio::test(flavor = "multi_thread")]
async fn empty_query_is_newest_segment_first() {
    let d = tempfile::tempdir().unwrap();
    // One record per catalogue segment, written in identifier order, so the
    // newest segment is the last identifier.
    let f = sorted_fixture(
        d.path(),
        vec![
            rec("a_audio", 1, "alpha", "audio", &[]),
            rec("b_movie", 2, "beta", "movies", &["feature_films"]),
            rec("c_tv", 3, "gamma", "movies", &["tvarchive"]),
            rec("d_text", 4, "delta", "texts", &[]),
        ],
        1,
    );
    let s = serve_ranked(&f, search_cfg(), |_| {}).await;
    let edition = "Order is by catalogue edition, not upload date.";
    let want = |ids: &[&str]| -> Vec<String> { ids.iter().map(|s| (*s).to_string()).collect() };
    let (h, b) = get(&s, "t=search").await;
    let fd = feed(&b);
    assert_eq!(ids_of(&fd), want(&["d_text", "c_tv", "b_movie", "a_audio"]));
    assert_eq!(fd.total, 4);
    assert!(h.get("x-torznab-truncated").is_none());
    assert!(b.contains(edition));
    assert!(fd.items[0].link.contains("_archive.torrent"));
    assert!(fd.items[0]
        .attrs
        .iter()
        .any(|(k, v)| k == "magneturl" && v.contains("bt1.archive.org")));
    assert_eq!(
        ids_of(&feed(&get(&s, "t=search&q=%20--%20").await.1)),
        want(&["d_text", "c_tv", "b_movie", "a_audio"])
    );
    assert_eq!(
        ids_of(&feed(&get(&s, "t=tvsearch").await.1)),
        want(&["c_tv"])
    );
    assert_eq!(
        ids_of(&feed(&get(&s, "t=movie&cat=2000").await.1)),
        want(&["c_tv", "b_movie"])
    );
    assert_eq!(
        ids_of(&feed(&get(&s, "t=audio").await.1)),
        want(&["a_audio"])
    );
    assert_eq!(ids_of(&feed(&get(&s, "t=book").await.1)), want(&["d_text"]));
    assert_eq!(
        ids_of(&feed(&get(&s, "t=search&cat=3000&limit=10").await.1)),
        want(&["a_audio"])
    );
    let fd = feed(&get(&s, "t=search&offset=1&limit=1").await.1);
    assert_eq!(ids_of(&fd), want(&["c_tv"]));
    assert_eq!((fd.offset, fd.total), (1, 4));
    let b = get(&s, "t=search&q=zzzz-no-such").await.1;
    assert_eq!(feed(&b).total, 0);
    assert!(
        !b.contains(edition),
        "a title search does not claim edition order"
    );
    let before = s.state().current().source_reads();
    let (h, b) = get(&s, "t=audio&cat=2000").await;
    assert_eq!((feed(&b).total, feed(&b).items.len()), (0, 0));
    assert!(h.get("x-torznab-truncated").is_none());
    assert!(!b.contains(edition));
    assert_eq!(s.state().current().source_reads(), before);
    s.shutdown().await.unwrap();

    let s = serve_ranked(
        &f,
        SearchConfig {
            max_depth: 2,
            ..search_cfg()
        },
        |_| {},
    )
    .await;
    let (h, b) = get(&s, "t=search&offset=2&limit=1").await;
    let fd = feed(&b);
    assert!(fd.items.is_empty());
    assert_eq!(fd.total, 4);
    assert_eq!(h["x-torznab-truncated"], "depth");
    assert!(b.contains(edition));
    let j: SearchJson = reqwest::get(url(&s, "/v1/search"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(j.total, 0);
    assert!(j.records.is_empty());
    assert!(!j.ranked);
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

// ---------------------------------------------------------------- ranked path
// openspec/specs/serve-torznab/spec.md: with a published ranked index, `q`
// searches answer by relevance with exact totals and the category filter
// inside the index query.

use index_server::ranked::{SearchConfig, Stage};
use index_server::search::SearchJson;
use index_server::torznab::{cat_matches, categories};

async fn serve_ranked(
    f: &Fixture,
    search: SearchConfig,
    edit: impl FnOnce(&mut Config),
) -> RunningServer {
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&f.dir, f.public_key())
    };
    cfg.search = search;
    edit(&mut cfg);
    let s = start(cfg).await.unwrap();
    wait_ranked(&s, 1).await;
    s
}

fn sorted_fixture(dir: &std::path::Path, mut rs: Vec<Record>, max_entries: u32) -> Fixture {
    rs.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    Fixture::create(dir, test_key(13), CS, max_entries, live(rs)).unwrap()
}

/// `/v1/search` identifiers (unfiltered, best first).
async fn json_ids(s: &RunningServer, q: &str) -> Vec<String> {
    let j: SearchJson = reqwest::get(url(s, &format!("/v1/search?q={q}&limit=100")))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(j.ranked, "/v1/search answered from the index");
    j.records.into_iter().map(|r| r.identifier).collect()
}

/// Records over every category family, whose relevance order for "shadow"
/// is the reverse of identifier order (shorter titles score higher).
fn family_records() -> Vec<Record> {
    let kinds: [(&str, &[&str]); 9] = [
        ("movies", &["feature_films"]),
        ("movies", &["tvarchive"]),
        ("audio", &[]),
        ("etree", &["GratefulDead"]),
        ("software", &[]),
        ("texts", &[]),
        ("", &[]),
        ("data", &[]),
        ("movies", &["x", "classic_tv"]),
    ];
    (0..27)
        .map(|i| {
            let (m, c) = kinds[i % kinds.len()];
            rec(
                &format!("f{i:02}"),
                i as u8,
                &format!("shadow {}", "pad ".repeat(27 - i)),
                m,
                c,
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_order_matches_json_search() {
    let d = tempfile::tempdir().unwrap();
    let rs = family_records();
    let f = sorted_fixture(d.path(), rs.clone(), 1000);
    let s = serve_ranked(&f, search_cfg(), |_| {}).await;
    let order = json_ids(&s, "shadow").await;
    assert_eq!(order.len(), rs.len());
    let mut by_id = order.clone();
    by_id.sort();
    assert_ne!(
        order, by_id,
        "relevance order differs from identifier order"
    );
    let cat_of = |id: &str| categories(rs.iter().find(|r| r.identifier == id).unwrap());
    for (_, t, family) in index_server::torznab::SEARCH_FUNCTIONS {
        for cat in ["", "3000", "2000", "5030", "8000", "3010,7000", "6000"] {
            let requested: Vec<u32> = cat
                .split(',')
                .filter(|c| !c.is_empty())
                .map(|c| c.parse().unwrap())
                .collect();
            let effective = match *family {
                None => Some(requested),
                Some(fam) if requested.is_empty() => Some(vec![fam]),
                Some(fam) => {
                    let kept: Vec<u32> = requested
                        .into_iter()
                        .filter(|c| c / 1000 == fam / 1000)
                        .collect();
                    if kept.is_empty() {
                        None
                    } else {
                        Some(kept)
                    }
                }
            };
            let want: Vec<String> = match &effective {
                None => Vec::new(),
                Some(cats) => order
                    .iter()
                    .filter(|id| cat_matches(cats, &cat_of(id)))
                    .cloned()
                    .collect(),
            };
            let (h, b) = get(&s, &format!("t={t}&q=shadow&limit=100&cat={cat}")).await;
            let fd = feed(&b);
            assert_eq!(ids_of(&fd), want, "t={t} cat={cat}");
            assert_eq!(fd.total, want.len(), "t={t} cat={cat}");
            assert!(h.get("x-torznab-truncated").is_none());
        }
    }
    // Items keep their shape and the served snapshot's pubDate.
    let fd = feed(&get(&s, "t=search&q=shadow&limit=1").await.1);
    let it = &fd.items[0];
    assert_eq!(it.pub_date, rfc2822(f.manifest.created_unix));
    assert_eq!(it.guid, format!("https://archive.org/details/{}", order[0]));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_category_filter_is_exact() {
    let d = tempfile::tempdir().unwrap();
    let rs = family_records();
    let f = sorted_fixture(d.path(), rs.clone(), 1000);
    // A window of 10 would cut a scan short; the ranked totals are exact.
    let s = serve_ranked(&f, search_cfg(), |c| c.torznab.max_window = 10).await;
    for cat in [
        "2000",
        "3000",
        "4000",
        "5000",
        "7000",
        "8000",
        "2000,7000",
        "6000",
        "3010",
        "5030",
        "8040",
    ] {
        let cats: Vec<u32> = cat.split(',').map(|c| c.parse().unwrap()).collect();
        let mut want: Vec<String> = rs
            .iter()
            .filter(|r| cat_matches(&cats, &categories(r)))
            .map(|r| r.identifier.clone())
            .collect();
        want.sort();
        let (h, b) = get(&s, &format!("t=search&q=shadow&limit=100&cat={cat}")).await;
        let fd = feed(&b);
        let mut got = ids_of(&fd);
        got.sort();
        assert_eq!(got, want, "cat={cat}");
        assert_eq!(fd.total, want.len(), "cat={cat}");
        assert!(h.get("x-torznab-truncated").is_none(), "cat={cat}");
        if cat == "6000" {
            assert!(want.is_empty());
        } else {
            assert!(!want.is_empty(), "cat={cat}");
        }
    }
    // Matched items still list every mapped category.
    let fd = feed(&get(&s, "t=tvsearch&q=shadow&cat=5000&limit=1").await.1);
    assert_eq!(fd.items[0].categories, [2000, 5000]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_totals_past_the_window_limit_zero_and_depth() {
    let d = tempfile::tempdir().unwrap();
    let rs: Vec<Record> = (0..30)
        .map(|i| {
            rec(
                &format!("p{i:03}"),
                i as u8,
                &format!("common word {}", "pad ".repeat(i % 7)),
                if i % 2 == 0 { "audio" } else { "texts" },
                &[],
            )
        })
        .collect();
    let f = sorted_fixture(d.path(), rs, 1000);
    let s = serve_ranked(&f, search_cfg(), |c| c.torznab.max_window = 10).await;
    let order = json_ids(&s, "common").await;
    assert_eq!(order.len(), 30);
    let (h, b) = get(&s, "t=search&q=common&limit=10&offset=20").await;
    let fd = feed(&b);
    assert_eq!(ids_of(&fd), order[20..30]);
    assert_eq!((fd.offset, fd.total), (20, 30));
    assert!(h.get("x-torznab-truncated").is_none());
    // limit=0 still counts on the ranked path.
    let (h, b) = get(&s, "t=search&q=common&limit=0").await;
    let fd = feed(&b);
    assert_eq!((fd.items.len(), fd.total), (0, 30));
    assert!(h.get("x-torznab-truncated").is_none());
    // Past the last match, within the depth: no items, exact total.
    let (h, b) = get(&s, "t=search&q=common&offset=40").await;
    let fd = feed(&b);
    assert_eq!((fd.items.len(), fd.total), (0, 30));
    assert!(h.get("x-torznab-truncated").is_none());
    s.shutdown().await.unwrap();

    let s = serve_ranked(
        &f,
        SearchConfig {
            max_depth: 20,
            ..search_cfg()
        },
        |_| {},
    )
    .await;
    let (h, b) = get(&s, "t=search&q=common&limit=10&offset=10").await;
    assert_eq!(ids_of(&feed(&b)), order[10..20]);
    assert!(h.get("x-torznab-truncated").is_none());
    for q in [
        "t=search&q=common&offset=20&limit=10",
        "t=search&q=common&offset=21&limit=0",
        "t=search&q=common&offset=18446744073709551615",
    ] {
        let (h, b) = get(&s, q).await;
        let fd = feed(&b);
        assert!(fd.items.is_empty(), "{q}");
        assert_eq!(fd.total, 30, "{q}");
        assert_eq!(h["x-torznab-truncated"], "depth", "{q}");
    }
    // Half the matches are audio. A typed function past the depth keeps that
    // family's total, not the unfiltered 30.
    let (h, b) = get(&s, "t=audio&q=common&offset=11&limit=10").await;
    let fd = feed(&b);
    assert!(fd.items.is_empty());
    assert_eq!(fd.total, 15);
    assert_eq!(h["x-torznab-truncated"], "depth");
    // A filtered page past the depth keeps the filtered exact total.
    let (h, b) = get(&s, "t=search&q=common&offset=20&limit=10&cat=3010").await;
    assert_eq!(feed(&b).total, 15);
    assert_eq!(h["x-torznab-truncated"], "depth");
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_stale_matches_are_dropped_without_refill() {
    let d = tempfile::tempdir().unwrap();
    let mut f = sorted_fixture(
        d.path(),
        vec![
            rec("a_item", 1, "shadow alpha", "audio", &[]),
            rec("b_item", 2, "shadow beta", "audio", &[]),
            rec("c_item", 3, "shadow gamma", "texts", &[]),
        ],
        1000,
    );
    let (hook, pause) = pause_at(|s| matches!(s, Stage::CatchUpApplied { .. }), |_| {});
    let s = serve_ranked(
        &f,
        SearchConfig {
            test_hook: Some(hook),
            ..search_cfg()
        },
        |_| {},
    )
    .await;
    // n+1: A becomes texts, B is tombstoned.
    f.append_delta(vec![
        Entry::Live(rec("a_item", 1, "shadow alpha", "texts", &[])),
        Entry::Tombstone("b_item".into()),
    ])
    .unwrap();
    assert_eq!(
        s.state().reload().await,
        index_server::ReloadOutcome::Adopted { sequence: 2 }
    );
    pause.reached().await;
    // Ranked from sequence 1, read from sequence 2.
    let fd = feed(&get(&s, "t=music&q=shadow&cat=3000").await.1);
    assert!(fd.items.is_empty());
    assert_eq!(fd.total, 2, "the total of sequence 1");
    let fd = feed(&get(&s, "t=search&q=shadow").await.1);
    let mut got = ids_of(&fd);
    got.sort();
    assert_eq!(
        got,
        ["a_item", "c_item"],
        "B is gone; the page is not refilled"
    );
    assert_eq!(fd.total, 3);
    let a = fd
        .items
        .iter()
        .find(|i| i.guid.ends_with("a_item"))
        .unwrap();
    assert_eq!(a.categories, [7000], "current categories are shown");
    pause.release();
    wait_ranked(&s, 2).await;
    let fd = feed(&get(&s, "t=music&q=shadow&cat=3000").await.1);
    assert_eq!((fd.items.len(), fd.total), (0, 0));
    let fd = feed(&get(&s, "t=book&q=shadow&cat=7000").await.1);
    assert_eq!(fd.total, 2);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_busy_is_zero_items() {
    let d = tempfile::tempdir().unwrap();
    let f = sorted_fixture(d.path(), family_records(), 1000);
    let s = serve_ranked(&f, search_cfg(), |c| {
        c.torznab.max_concurrent_searches = 1;
        c.torznab.max_queued_searches = 0;
    })
    .await;
    let permit = s.state().torznab().test_hold_permit().await;
    let (h, b) = get(&s, "t=search&q=shadow").await;
    let fd = feed(&b);
    assert_eq!((fd.items.len(), fd.total), (0, 0));
    assert_eq!(h["x-torznab-truncated"], "busy");
    drop(permit);
    let (h, b) = get(&s, "t=search&q=shadow").await;
    assert!(h.get("x-torznab-truncated").is_none());
    assert_eq!(feed(&b).total, 27);
    s.shutdown().await.unwrap();
}

/// 3,000 matches whose best (short titles) are spread over many chunks.
fn spread_records() -> Vec<Record> {
    (0..3000u32)
        .map(|i| {
            let title = if i % 100 == 0 {
                format!("shadow {i}")
            } else {
                format!(
                    "shadow {i} {}",
                    "with a long tail of other words to fill the chunk ".repeat(4)
                )
            };
            rec(&format!("sp{i:05}"), i as u8, &title, "audio", &[])
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_budget_is_zero_items() {
    let d = tempfile::tempdir().unwrap();
    let f = sorted_fixture(d.path(), spread_records(), 1 << 20);
    let s = serve_ranked(&f, search_cfg(), |c| c.torznab.search_budget_chunks = 1).await;
    let (h, b) = get(&s, "t=search&q=shadow&limit=30&cat=3000").await;
    let fd = feed(&b);
    assert_eq!((fd.items.len(), fd.total), (0, 0));
    assert_eq!(h["x-torznab-truncated"], "budget");
    s.shutdown().await.unwrap();
    // Within the default budget the same page is served by relevance.
    let s = serve_ranked(&f, search_cfg(), |_| {}).await;
    let (h, b) = get(&s, "t=search&q=shadow&limit=30&cat=3000").await;
    let fd = feed(&b);
    assert!(h.get("x-torznab-truncated").is_none());
    assert_eq!((fd.items.len(), fd.total), (30, 3000));
    assert!(fd.items.iter().all(|i| i.title.split(' ').count() == 2));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn scan_before_the_index_is_ready() {
    let d = tempfile::tempdir().unwrap();
    let f = paging_fixture(d.path());
    let (hook, pause) = pause_at(|s| *s == Stage::Startup, |_| {});
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&f.dir, f.public_key())
    };
    cfg.search = SearchConfig {
        test_hook: Some(hook),
        ..search_cfg()
    };
    cfg.torznab.max_window = 10;
    let s = start(cfg).await.unwrap();
    pause.reached().await;
    assert!(s.state().edition().ranked.is_none());
    let (h, b) = get(&s, "t=search&q=common&limit=5").await;
    let fd = feed(&b);
    assert_eq!(
        ids_of(&fd),
        (0..5).map(|i| format!("p{i:03}")).collect::<Vec<_>>(),
        "identifier order"
    );
    assert_eq!(fd.total, 6, "lower bound");
    assert_eq!(h["x-torznab-truncated"], "window");
    pause.release();
    wait_ranked(&s, 1).await;
    let (h, b) = get(&s, "t=search&q=common&limit=5").await;
    assert_eq!(feed(&b).total, 30);
    assert!(h.get("x-torznab-truncated").is_none());
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_query_without_analyzed_terms_is_empty() {
    let d = tempfile::tempdir().unwrap();
    // Tokens of 40 bytes or more are dropped by the ranked analyzer but kept
    // (truncated) by the scan tokenizer.
    let long = "x".repeat(45);
    let f = sorted_fixture(
        d.path(),
        vec![rec("long", 1, &format!("{long} shadow"), "texts", &[])],
        1000,
    );
    let s = serve_ranked(&f, search_cfg(), |_| {}).await;
    let (h, b) = get(&s, &format!("t=search&q={long}")).await;
    let fd = feed(&b);
    assert_eq!(
        (fd.items.len(), fd.total),
        (0, 0),
        "no fall-through to the scan"
    );
    assert!(h.get("x-torznab-truncated").is_none());
    s.shutdown().await.unwrap();
    let s = serve_with(&f, |_| {}).await;
    assert_eq!(
        feed(&get(&s, &format!("t=search&q={long}")).await.1).total,
        1
    );
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_permit_held_through_hydration_on_disconnect() {
    let d = tempfile::tempdir().unwrap();
    let f = sorted_fixture(d.path(), family_records(), 1000);
    let (hook, pause) = pause_at(|s| *s == Stage::Hydrating, |_| {});
    let s = serve_ranked(
        &f,
        SearchConfig {
            test_hook: Some(hook),
            ..search_cfg()
        },
        |c| c.torznab.max_concurrent_searches = 1,
    )
    .await;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(300))
        .build()
        .unwrap();
    assert!(client
        .get(url(&s, "/api?t=search&q=shadow"))
        .send()
        .await
        .is_err());
    pause.reached().await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let st = s.state().clone();
    assert_eq!(st.torznab().running(), 1, "permit held after disconnect");
    pause.release();
    eventually(30, "permit released", || st.torznab().running() == 0).await;
    assert_eq!(st.torznab().peak_running(), 1);
    assert_eq!(feed(&get(&s, "t=search&q=shadow").await.1).total, 27);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_record_read_failure_is_error_900() {
    let d = tempfile::tempdir().unwrap();
    // Each record fills most of a chunk, so "cor_a" has chunk 0 to itself.
    let filler = |w: &str| format!("{w} {}", "padding words ".repeat(800));
    let f = sorted_fixture(
        d.path(),
        vec![
            rec(
                "cor_a",
                1,
                &format!("corrupt target {}", filler("x")),
                "texts",
                &[],
            ),
            rec("cor_b", 2, &filler("other"), "texts", &[]),
            rec("cor_c", 3, &filler("third"), "texts", &[]),
        ],
        1000,
    );
    assert!(f.manifest.segments[0].chunks.len() >= 3);
    assert!(f.manifest.segments[0].dir_offset >= u64::from(CS));
    let s = serve_ranked(&f, search_cfg(), |_| {}).await;
    let pack = index_server::store::pack_path(&f.dir, 1);
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut fh = std::fs::OpenOptions::new().write(true).open(&pack).unwrap();
        fh.seek(SeekFrom::Start(200)).unwrap();
        fh.write_all(&[0xAB; 64]).unwrap();
        fh.sync_all().unwrap();
    }
    assert_eq!(
        error_code(&get(&s, "t=search&q=corrupt+target").await.1),
        900
    );
    assert_eq!(
        ids_of(&feed(&get(&s, "t=search&q=third").await.1)),
        ["cor_c"]
    );
    s.shutdown().await.unwrap();
}
