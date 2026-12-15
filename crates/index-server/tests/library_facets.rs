//! Facet oracle is independent of selection code: postings + planted corpus truth.
use index_format::{Entry, Record};
use index_server::{
    library::{
        self,
        http::{FilterEcho, Parameters, Year},
        ranking::Mode,
    },
    testing::{test_key, Fixture},
    AppState, Config,
};
use library_format::{Field, Head, Row, SnapshotWriter};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    time::Instant,
};
use tantivy::{collector::TopDocs, query::AllQuery};
#[derive(Clone)]
struct Expected {
    record: Record,
    year: Option<u16>,
    languages: Vec<String>,
    boundary: bool,
}
struct Corpus {
    _dir: tempfile::TempDir,
    state: AppState,
    cfg: Config,
    expected: Vec<Expected>,
}
fn corpus(n: usize, search_threads: usize) -> Corpus {
    let dir = tempfile::tempdir().unwrap();
    let mut expected = Vec::new();
    let source = dir.path().join("source");
    fs::create_dir_all(source.join("snapshots")).unwrap();
    let mut w =
        SnapshotWriter::new(File::create(source.join("snapshots/ab.jsonl")).unwrap()).unwrap();
    for i in 0..n {
        let raw = match i % 8 {
            0 => json!(["fre", "fra", "French", "fr"]),
            1 => json!(["English", "fra"]),
            2 => json!(["ger", "deu"]),
            3 => json!("mul"),
            4 => json!("eng; fre"),
            5 => Value::Null,
            6 => json!("Arabic"),
            _ => json!("english-handwritten"),
        };
        let date = match i % 8 {
            0 => json!("1979"),
            1 => json!("1980"),
            2 => json!("1"),
            3 => json!("9999"),
            4 => json!("1900-02-29"),
            5 => json!(["1979", "1980"]),
            6 => Value::Null,
            _ => json!("2000-02-29"),
        };
        let date = if i % 8 == 2 { json!("0001") } else { date };
        let mut year = match i % 8 {
            0 => Some(1979),
            1 => Some(1980),
            2 => Some(1),
            3 => Some(9999),
            7 => Some(2000),
            _ => None,
        };
        let mut languages = match i % 8 {
            0 => vec!["fr".into()],
            1 => vec!["en".into(), "fr".into()],
            2 => vec!["de".into()],
            6 => vec!["ar".into()],
            _ => vec![],
        };
        let title = if i < 9 {
            "boundary nine ten common"
        } else if i == 9 {
            "boundary ten common"
        } else if i.is_multiple_of(2) {
            "boundary common"
        } else {
            "common"
        };
        let title = if n >= 10000 {
            format!(
                "{title}{}{}",
                if i.is_multiple_of(10) { " decile" } else { "" },
                if i.is_multiple_of(100) {
                    " centile"
                } else {
                    ""
                }
            )
        } else {
            title.to_owned()
        };
        let r = Record {
            identifier: format!("item-{i:06}"),
            infohash: [(i % 250 + 1) as u8; 20],
            title,
            size: 100,
            mediatype: if i.is_multiple_of(3) {
                "audio"
            } else {
                "texts"
            }
            .into(),
            collections: vec![],
        };
        if !i.is_multiple_of(13) {
            let mut hash = r.infohash;
            if i.is_multiple_of(17) {
                hash = [0; 20];
            }
            w.push(&Row {
                identifier: r.identifier.clone(),
                btih: hash,
                source_updated: Field::default(),
                creator: Field::source(Some(&json!("A Person")), true),
                subject: Field::default(),
                date: Field::source(Some(&date), true),
                language: Field::source(Some(&raw), true),
                description: Field::default(),
            })
            .unwrap();
        }
        if i.is_multiple_of(13) || i.is_multiple_of(17) {
            year = None;
            languages.clear();
        }
        expected.push(Expected {
            record: r,
            year,
            languages,
            boundary: i < 9,
        });
    }
    let (rows, bytes, sha256) = w.finish().unwrap();
    let head = Head {
        version: 1,
        lineage: "a".into(),
        sweep: "ab".into(),
        generation: 1,
        query: "*:*".into(),
        projection: "short".into(),
        file: "ab.jsonl".into(),
        rows,
        bytes,
        sha256,
        counters: Default::default(),
    };
    fs::write(
        source.join("library.json"),
        serde_json::to_vec(&head).unwrap(),
    )
    .unwrap();
    let f = Fixture::create(
        dir.path().join("data"),
        test_key(21),
        16384,
        if n >= 10000 { n as u32 } else { 1000 },
        expected
            .iter()
            .map(|e| Entry::Live(e.record.clone()))
            .collect(),
    )
    .unwrap();
    let mut cfg = Config::new(&f.dir, f.public_key());
    cfg.search.enabled = false;
    cfg.library.source = Some(source);
    cfg.library.settings.max_bytes = 500_000_000;
    cfg.library.settings.max_lag_secs = 600;
    cfg.library.settings.search_threads = search_threads;
    cfg.library.settings.rebuild_secs = 1;
    let state = AppState::from_config(&cfg).unwrap();
    assert!(library::tick(&state, library::now() - 20, |_| Ok(())).unwrap());
    Corpus {
        _dir: dir,
        state,
        cfg,
        expected,
    }
}
fn params(year: Option<(u16, u16)>, languages: &[&str], media: Option<&str>) -> Parameters {
    Parameters {
        filters: FilterEcho {
            kind: media.map(str::to_owned),
            year: year.map(|(min, max)| Year { min, max }),
            languages: languages.iter().map(|s| s.to_string()).collect(),
        },
        identity: None,
        has_metadata_filters: year.is_some() || !languages.is_empty(),
        facets: vec!["language".into(), "year".into()],
    }
}
fn keeps(e: &Expected, f: &FilterEcho) -> bool {
    f.kind.as_ref().is_none_or(|m| m == &e.record.mediatype)
        && f.year
            .as_ref()
            .is_none_or(|r| e.year.is_some_and(|y| y >= r.min && y <= r.max))
        && (f.languages.is_empty() || f.languages.iter().any(|l| e.languages.contains(l)))
}
fn oracle(
    c: &Corpus,
    q: &library::QueryReader<'_>,
    text: &str,
    f: &FilterEcho,
) -> (Vec<usize>, Vec<usize>) {
    let terms = q.analyze(text);
    if terms.is_empty() {
        return (vec![], vec![]);
    }
    let docs = q
        .searcher()
        .search(
            &AllQuery,
            &TopDocs::with_limit(c.expected.len().max(1)).order_by_score(),
        )
        .unwrap();
    let mut strong = Vec::new();
    let mut weak = Vec::new();
    for (_, addr) in docs {
        let hit = q.hit(addr).unwrap();
        let i = c
            .expected
            .iter()
            .position(|e| e.record.identifier == hit.identifier)
            .unwrap();
        let e = &c.expected[i];
        if !keeps(e, f) {
            continue;
        }
        let matched = q.matched_fields(addr, &terms).unwrap();
        let count = matched
            .iter()
            .filter(|(term, fields)| {
                !fields.is_empty()
                    || (term.len() == 4
                        && term.parse::<u16>().ok().is_some_and(|y| e.year == Some(y)))
            })
            .count();
        if count == terms.len() {
            strong.push(i);
        } else if terms.len() > 1 && count >= terms.len().div_ceil(2) {
            weak.push(i);
        }
    }
    if strong.len() >= 10 {
        weak.clear();
    }
    (strong, weak)
}
fn check(c: &Corpus, text: &str, p: &Parameters, limit: u64) -> Value {
    let ed = c.state.edition();
    let r = ed.library.as_ref().unwrap();
    let q = r.acquire(&ed.snapshot).unwrap();
    let f = &p.filters;
    let ranking = q
        .rank(
            text,
            &library::ranking::Filters {
                mediatype: f.kind.clone(),
                years: f.year.as_ref().map(|y| (y.min, y.max)),
                languages: f.languages.clone(),
            },
            Mode::Blended,
            0,
            0,
        )
        .unwrap();
    let (strong, weak) = oracle(c, &q, text, f);
    assert_eq!(
        (ranking.strong_total, ranking.weak_total),
        (strong.len() as u64, weak.len() as u64),
        "answer {text}"
    );
    let mut media = BTreeMap::new();
    for i in strong.iter().chain(&weak) {
        *media
            .entry(c.expected[*i].record.mediatype.clone())
            .or_insert(0u64) += 1;
    }
    assert_eq!(ranking.counts, media);
    let facets = q
        .facets(
            text,
            p,
            &p.facets,
            limit,
            (ranking.strong_total, ranking.weak_total),
        )
        .unwrap();
    for name in [&"language".to_string(), &"year".to_string()] {
        let mut base = f.clone();
        if name == "language" {
            base.languages.clear();
        } else {
            base.year = None;
        }
        let (s, w) = oracle(c, &q, text, &base);
        let ranked = q
            .rank(
                text,
                &library::ranking::Filters {
                    mediatype: base.kind.clone(),
                    years: base.year.as_ref().map(|y| (y.min, y.max)),
                    languages: base.languages.clone(),
                },
                Mode::Blended,
                0,
                0,
            )
            .unwrap();
        assert_eq!(
            (ranked.strong_total, ranked.weak_total),
            (s.len() as u64, w.len() as u64),
            "filtered-base parity"
        );
        let value = &facets[name.as_str()];
        if s.len() as u64 > limit || w.len() as u64 > limit {
            assert!(value.is_null(), "{name} threshold");
            continue;
        }
        assert_eq!(value["scope"], serde_json::to_value(base).unwrap());
        assert_eq!(value["strong_total"], s.len());
        assert_eq!(value["weak_total"], w.len());
        let selected: Vec<_> = s.iter().chain(&w).map(|i| &c.expected[*i]).collect();
        if name == "language" {
            let mut counts = BTreeMap::new();
            let mut unknown = 0;
            for e in &selected {
                if e.languages.is_empty() {
                    unknown += 1;
                }
                for code in &e.languages {
                    *counts.entry(code.clone()).or_insert(0u64) += 1;
                }
            }
            let got: BTreeMap<String, u64> = value["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    (
                        v["code"].as_str().unwrap().into(),
                        v["count"].as_u64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(got, counts);
            assert_eq!(value["unknown"], unknown);
        } else {
            let mut buckets = BTreeMap::new();
            let mut years = Vec::new();
            for e in &selected {
                if let Some(y) = e.year {
                    years.push(y);
                    *buckets.entry((y / 10 * 10).max(1)).or_insert(0u64) += 1;
                }
            }
            let got: BTreeMap<u16, u64> = value["buckets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    (
                        v["min"].as_u64().unwrap() as u16,
                        v["count"].as_u64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(got, buckets);
            assert_eq!(value["min"], json!(years.iter().min()));
            assert_eq!(value["max"], json!(years.iter().max()));
            assert_eq!(value["unknown"], selected.len() - years.len());
        }
    }
    facets
}
#[test]
fn independent_matrix_and_planted_boundaries() {
    let c = corpus(80, 2);
    let e = c.state.edition();
    let q = e.library.as_ref().unwrap().acquire(&e.snapshot).unwrap();
    for (text, n) in [
        ("absent boundary", 0),
        ("boundary nine", 9),
        ("boundary ten", 10),
    ] {
        let (s, _) = oracle(&c, &q, text, &params(None, &[], None).filters);
        assert_eq!(s.len(), n);
        assert_eq!(s.iter().copied().collect::<BTreeSet<_>>(), (0..n).collect());
        if n == 9 {
            assert_eq!(
                s.iter().copied().collect::<BTreeSet<_>>(),
                c.expected
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.boundary)
                    .map(|(i, _)| i)
                    .collect()
            );
        }
    }
    for text in [
        "absent boundary",
        "boundary nine",
        "boundary ten",
        "common",
        "1979 boundary",
        &"x".repeat(80),
    ] {
        for years in [None, Some((1979, 1980)), Some((1, 9999))] {
            for langs in [&[][..], &["fr"][..], &["fr", "en"][..], &["zz"][..]] {
                for media in [None, Some("audio")] {
                    check(&c, text, &params(years, langs, media), 1000);
                }
            }
        }
    }
}
#[test]
fn facet_click_counts_follow_strong_or_total_contract() {
    let c = corpus(80, 2);
    let e = c.state.edition();
    let q = e.library.as_ref().unwrap().acquire(&e.snapshot).unwrap();
    for text in ["common", "boundary nine"] {
        let p = params(None, &[], None);
        let facets = check(&c, text, &p, 1000);
        for v in facets["language"]["values"].as_array().unwrap() {
            let code = v["code"].as_str().unwrap();
            let rank = q
                .rank(
                    text,
                    &library::ranking::Filters {
                        languages: vec![code.into()],
                        ..Default::default()
                    },
                    Mode::Blended,
                    0,
                    0,
                )
                .unwrap();
            let count = if facets["language"]["weak_total"] == 0 {
                rank.strong_total
            } else {
                rank.total
            };
            assert_eq!(v["count"], count);
        }
        for v in facets["year"]["buckets"].as_array().unwrap() {
            let lo = v["min"].as_u64().unwrap() as u16;
            let hi = v["max"].as_u64().unwrap() as u16;
            let rank = q
                .rank(
                    text,
                    &library::ranking::Filters {
                        years: Some((lo, hi)),
                        ..Default::default()
                    },
                    Mode::Blended,
                    0,
                    0,
                )
                .unwrap();
            let count = if facets["year"]["weak_total"] == 0 {
                rank.strong_total
            } else {
                rank.total
            };
            assert_eq!(v["count"], count);
        }
    }
}
#[test]
fn multithread_limit_boundaries_and_empty_analysis() {
    let c = corpus(1100, 4);
    let e = c.state.edition();
    let q = e.library.as_ref().unwrap().acquire(&e.snapshot).unwrap();
    assert!(!q.searcher().segment_readers().is_empty());
    for n in [0, 8, 9, 10, 11, 1099, 1100, 1101] {
        for p in [
            params(None, &[], None),
            params(Some((1979, 1980)), &["fr"], Some("audio")),
        ] {
            for text in ["boundary nine", "boundary ten", "common", &"x".repeat(80)] {
                check(&c, text, &p, n);
            }
        }
    }
    let p = params(None, &[], None);
    assert!(q
        .facets("common", &p, &p.facets, 10000, (0, 0))
        .unwrap_err()
        .to_string()
        .contains("parity"));
}
#[test]
fn facet_wire_validation_and_opt_in() {
    for v in [
        "",
        ",year",
        "language,",
        "other",
        "year,year,year,year,year,year,year,year,year",
    ] {
        let p = HashMap::from([("facets".into(), v.into())]);
        assert!(Parameters::parse(&p).is_err());
    }
    let p = Parameters::parse(&HashMap::from([(
        "facets".into(),
        "YEAR, language,YEAR".into(),
    )]))
    .unwrap();
    assert_eq!(p.facets, vec!["year", "language"]);
    let c = corpus(12, 2);
    let e = c.state.edition();
    let q = e.library.as_ref().unwrap().acquire(&e.snapshot).unwrap();
    let scope = params(None, &[], None);
    let base = q
        .rank("common", &Default::default(), Mode::Blended, 0, 0)
        .unwrap();
    let result = q
        .facets(
            "common",
            &scope,
            &["year".into()],
            1000,
            (base.strong_total, base.weak_total),
        )
        .unwrap();
    assert!(result.get("language").is_none());
}
#[test]
fn normalization_rebuild_and_package_diagnostics() {
    let c = corpus(80, 1);
    let old = c.state.edition().library.clone().unwrap();
    assert_eq!(old.payload().normalization, 2);
    assert!(old.payload().counts.language_present > 0);
    assert!(old.payload().counts.language_unmapped > 0);
    assert!(!old.payload().language_diagnostics.values.is_empty());
    // Both an upgrade from v1 and rollback from a simulated future v3 rebuild.
    let mut old = old;
    for incompatible in [1, 3] {
        let index = tantivy::Index::open_in_dir(old.generation_dir()).unwrap();
        let mut writer: tantivy::IndexWriter =
            index.writer_with_num_threads(1, 15_000_000).unwrap();
        writer.set_merge_policy(Box::new(tantivy::merge_policy::NoMergePolicy));
        let mut p = old.payload().clone();
        p.normalization = incompatible;
        let mut commit = writer.prepare_commit().unwrap();
        commit.set_payload(&serde_json::to_string(&p).unwrap());
        commit.commit().unwrap();
        writer.wait_merging_threads().unwrap();
        let restart = AppState::from_config(&c.cfg).unwrap();
        assert!(restart.edition().library.is_none());
        library::tick(&restart, library::now(), |_| Ok(())).unwrap();
        let new = restart.edition().library.clone().unwrap();
        assert_eq!(new.payload().source, old.payload().source);
        assert_ne!(new.generation(), old.generation());
        assert_eq!(new.payload().normalization, 2);
        old = new;
    }
}
#[test]
#[ignore = "local mechanism measurement, not a release capacity gate"]
fn broad_local_measurement() {
    let started = Instant::now();
    let c = corpus(1_000_000, 1);
    let build = started.elapsed();
    let e = c.state.edition();
    let q = e.library.as_ref().unwrap().acquire(&e.snapshot).unwrap();
    let mut out = Vec::new();
    for text in ["common", "decile", "centile", "boundary nine"] {
        for (name, p) in [
            ("none", params(None, &[], None)),
            ("year", params(Some((1979, 1980)), &[], None)),
            ("language", params(None, &["fr"], None)),
            ("both", params(Some((1979, 1980)), &["fr"], None)),
        ] {
            let f = library::ranking::Filters {
                mediatype: p.filters.kind.clone(),
                years: p.filters.year.as_ref().map(|y| (y.min, y.max)),
                languages: p.filters.languages.clone(),
            };
            let start = Instant::now();
            let ranked = q.rank(text, &f, Mode::Blended, 0, 0).unwrap();
            let rank_time = start.elapsed();
            let start = Instant::now();
            let facets = q
                .facets(
                    text,
                    &p,
                    &p.facets,
                    1_000_000,
                    (ranked.strong_total, ranked.weak_total),
                )
                .unwrap();
            out.push(json!({"query":text,"filter":name,"strong":ranked.strong_total,"weak":ranked.weak_total,"rank_ms":rank_time.as_secs_f64()*1000.,"facet_ms":start.elapsed().as_secs_f64()*1000.,"facets_available":!facets["language"].is_null()}));
        }
    }
    let value = json!({"documents":1_000_000,"search_threads":1,"build_seconds":build.as_secs_f64(),"queries":out});
    if let Some(path) = std::env::var_os("LIBRARY_FACET_MEASUREMENT") {
        fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    } else {
        eprintln!("{value}");
    }
}
#[tokio::test]
async fn http_matrix_matches_oracle_and_filtered_base_parity() {
    let c = corpus(40, 2);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1/search", listener.local_addr().unwrap());
    let app =
        index_server::router(c.state.clone()).layer(axum::Extension(axum::extract::ConnectInfo(
            index_server::client_addr::ObservedPeer::new("127.0.0.1:1234".parse().unwrap(), false),
        )));
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = reqwest::Client::new();
    for text in [
        "boundary nine",
        "boundary ten",
        "absent boundary",
        "common",
        &"x".repeat(80),
    ] {
        for years in [None, Some((1979, 1980))] {
            for langs in [&[][..], &["fr", "en"][..], &["eng"][..]] {
                for media in [None, Some("audio")] {
                    let p = params(years, langs, media);
                    let expected = check(&c, text, &p, 1_000_000);
                    let mut inputs = vec![
                        ("mode", "library".to_owned()),
                        ("q", text.to_owned()),
                        ("facets", "language,year".to_owned()),
                    ];
                    if let Some((lo, hi)) = years {
                        inputs.push(("year", format!("{lo}-{hi}")));
                    }
                    if !langs.is_empty() {
                        inputs.push(("language", langs.join(",")));
                    }
                    if let Some(m) = media {
                        inputs.push(("type", m.into()));
                    }
                    let response = client.get(&base).query(&inputs).send().await.unwrap();
                    assert_eq!(response.status(), 200);
                    let value: Value = response.json().await.unwrap();
                    assert_eq!(value["library"]["facets"], expected, "HTTP oracle {text}");
                    let ed = c.state.edition();
                    let q = ed.library.as_ref().unwrap().acquire(&ed.snapshot).unwrap();
                    let (s, w) = oracle(&c, &q, text, &p.filters);
                    assert_eq!(value["total"], s.len() + w.len());
                }
            }
        }
    }
    task.abort();
}
