//! Real QueryReader evaluation. Frozen fixtures and historical baseline are read-only.
use index_format::{Entry, Record};
use index_server::{
    library::{
        self,
        ranking::{Filters, Mode},
    },
    testing::{test_key, Fixture},
    AppState, Config,
};
use library_format::{Counters, Field, Head, Row, SnapshotWriter};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    path::PathBuf,
};
fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/library-search")
        .join(name);
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
struct Corpus {
    _dir: tempfile::TempDir,
    state: AppState,
}
fn corpus(docs: &Value, prose: bool) -> Corpus {
    let dir = tempfile::tempdir().unwrap();
    let mut records: Vec<Record> = docs
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, v)| Record {
            identifier: v["id"].as_str().unwrap().into(),
            infohash: [(i + 1) as u8; 20],
            title: v["title"].as_str().unwrap().into(),
            size: 100,
            mediatype: v["mediatype"].as_str().unwrap_or("texts").into(),
            collections: vec![],
        })
        .collect();
    records.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    let f = Fixture::create(
        dir.path().join("data"),
        test_key(33),
        16384,
        1000,
        records.iter().cloned().map(Entry::Live).collect(),
    )
    .unwrap();
    let source = dir.path().join("source");
    fs::create_dir_all(source.join("snapshots")).unwrap();
    let mut writer =
        SnapshotWriter::new(File::create(source.join("snapshots/ab.jsonl")).unwrap()).unwrap();
    for r in &records {
        let v = docs
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == r.identifier)
            .unwrap();
        let date = v.get("date").cloned().or_else(|| {
            v.get("year")
                .filter(|v| !v.is_null())
                .map(|v| json!(v.to_string()))
        });
        writer
            .push(&Row {
                identifier: r.identifier.clone(),
                btih: r.infohash,
                source_updated: Field::default(),
                creator: Field::source(v.get("creator"), true),
                subject: Field::source(v.get("subject"), true),
                date: Field::source(date.as_ref(), true),
                language: Field::source(v.get("language"), true),
                description: Field::description(v.get("description"), prose),
            })
            .unwrap();
    }
    let (rows, bytes, sha256) = writer.finish().unwrap();
    let head = Head {
        version: 1,
        lineage: "a".into(),
        sweep: "ab".into(),
        generation: 1,
        query: "*:*".into(),
        projection: if prose { "prose" } else { "short" }.into(),
        file: "ab.jsonl".into(),
        rows,
        bytes,
        sha256,
        counters: Counters::default(),
    };
    fs::write(
        source.join("library.json"),
        serde_json::to_vec(&head).unwrap(),
    )
    .unwrap();
    let mut cfg = Config::new(&f.dir, f.public_key());
    cfg.search.enabled = false;
    cfg.library.source = Some(source);
    cfg.library.settings.max_bytes = 100_000_000;
    cfg.library.settings.max_lag_secs = 600;
    cfg.library.settings.description = prose;
    let state = AppState::from_config(&cfg).unwrap();
    assert!(library::tick(&state, library::now(), |_| Ok(())).unwrap());
    Corpus { _dir: dir, state }
}
fn rank(
    c: &Corpus,
    text: &str,
    filters: &Filters,
    mode: Mode,
    offset: u64,
    limit: u64,
) -> library::ranking::Page {
    let e = c.state.edition();
    let q = e.library.as_ref().unwrap().acquire(&e.snapshot).unwrap();
    q.rank(text, filters, mode, offset, limit).unwrap()
}
fn evaluate(split: &str, docs: Value, queries: Value, grades: Value) -> Value {
    let mut all = Vec::new();
    for prose in [false, true] {
        let c = corpus(&docs, prose);
        for mode in [Mode::Strict, Mode::Blended] {
            let mut queries_out = Vec::new();
            let mut sums: BTreeMap<
                String,
                (
                    usize,
                    usize,
                    usize,
                    f64,
                    f64,
                    f64,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                ),
            > = BTreeMap::new();
            for query in queries.as_array().unwrap() {
                let id = query["id"].as_str().unwrap();
                let text = query["text"].as_str().unwrap();
                let j = grades["queries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|g| g["query_id"] == id)
                    .unwrap();
                let p = rank(&c, text, &Filters::default(), mode, 0, 10);
                let gs = j["grades"].as_array().unwrap();
                let grade = |id: &str| {
                    gs.iter()
                        .find(|g| g["candidate_id"] == id)
                        .map_or(0, |g| g["grade"].as_u64().unwrap())
                };
                let positives = gs
                    .iter()
                    .filter(|g| g["grade"].as_u64().unwrap() >= 2)
                    .count();
                let rr = p
                    .records
                    .iter()
                    .position(|id| grade(id) >= 2)
                    .map_or(0., |i| 1. / (i + 1) as f64);
                let recall = p.records.iter().filter(|id| grade(id) >= 2).count() as f64
                    / positives.max(1) as f64;
                let dcg = |grades: Vec<u64>| {
                    grades
                        .iter()
                        .take(10)
                        .enumerate()
                        .map(|(i, g)| ((1u64 << g) - 1) as f64 / ((i + 2) as f64).log2())
                        .sum::<f64>()
                };
                let mut ideal: Vec<u64> = gs.iter().map(|g| g["grade"].as_u64().unwrap()).collect();
                ideal.sort_by(|a, b| b.cmp(a));
                let idcg = dcg(ideal);
                let ndcg = if idcg > 0. {
                    dcg(p.records.iter().map(|id| grade(id)).collect()) / idcg
                } else {
                    0.
                };
                let fp = p.records.iter().filter(|id| grade(id) == 0).count();
                let weak = p.records.iter().filter(|id| grade(id) == 1).count();
                let intent = j["intent"].as_str().unwrap_or("unknown");
                assert_eq!(
                    p.records.len(),
                    p.records.iter().collect::<BTreeSet<_>>().len()
                );
                for group in ["ALL", intent] {
                    let a = sums.entry(group.into()).or_default();
                    a.0 += 1;
                    a.1 += usize::from(positives > 0);
                    a.2 += usize::from(idcg > 0.);
                    if positives > 0 {
                        a.3 += rr;
                        a.5 += recall;
                    }
                    if idcg > 0. {
                        a.4 += ndcg;
                    }
                    a.6 += usize::from(p.records.is_empty());
                    a.7 += fp;
                    a.8 += p.records.len();
                    a.9 += usize::from(gs.is_empty() && !p.records.is_empty());
                    a.10 += weak;
                }
                queries_out.push(json!({"id":id,"query":text,"intent":intent,"records":p.records,"strong_total":p.strong_total,"weak_total":p.weak_total,"total":p.total,"rr10":(positives>0).then_some(rr),"ndcg10":(idcg>0.).then_some(ndcg),"recall10":(positives>0).then_some(recall),"false_positive_hits":fp,"grade1_hits":weak}));
            }
            let groups:Value=sums.into_iter().map(|(key,a)|{let mean=|v:f64,n:usize|if n>0{Some(v/n as f64)}else{None};(key,json!({"queries":a.0,"binary_n":a.1,"graded_n":a.2,"mrr10":mean(a.3,a.1),"ndcg10":mean(a.4,a.2),"recall10":mean(a.5,a.1),"empty_rate":a.6 as f64/a.0 as f64,"false_positive_hits":a.7,"returned_hits":a.8,"no_positive_nonempty_queries":a.9,"grade1_hits":a.10}))}).collect::<serde_json::Map<_,_>>().into();
            all.push(json!({"split":split,"prose":prose,"mode":mode,"groups":groups,"queries":queries_out}));
        }
    }
    json!(all)
}
#[test]
fn development_policy_and_original_cutoffs() {
    let docs = fixture("records.json");
    let cases = fixture("queries.json");
    let c = corpus(&docs, true);
    for case in cases.as_array().unwrap() {
        let p = rank(
            &c,
            case["query"].as_str().unwrap(),
            &Filters::default(),
            Mode::Blended,
            0,
            10,
        );
        let within = case["within"].as_u64().unwrap() as usize;
        let pass = case["relevant"].as_array().unwrap().iter().all(|id| {
            p.records
                .iter()
                .take(within)
                .any(|h| h == id.as_str().unwrap())
        });
        eprintln!("development {} pass={pass} {:?}", case["query"], p.records);
        assert!(
            !case["required_today"].as_bool().unwrap() || pass,
            "original baseline regression"
        );
    }
}
#[test]
fn strict_priority_filters_paging_and_bounds() {
    let docs = json!([{"id":"a","title":"owl dusk","year":1979,"language":"English","mediatype":"audio"},{"id":"b","title":"owl","year":1979,"language":"English","mediatype":"audio"},{"id":"c","title":"dusk","year":1980,"language":"Arabic","mediatype":"texts"},{"id":"d","title":"owl","year":1979,"language":"English","mediatype":"audio"}]);
    let c = corpus(&docs, true);
    let f = Filters {
        mediatype: Some("audio".into()),
        years: Some((1979, 1979)),
        languages: vec!["en".into()],
    };
    let p = rank(&c, "owl dusk", &f, Mode::Blended, 0, 10);
    assert_eq!(p.records, vec!["a", "b", "d"]);
    assert_eq!((p.strong_total, p.weak_total, p.total), (1, 2, 3));
    assert_eq!(p.counts.values().sum::<u64>(), 3);
    for n in 0..3 {
        let page = rank(&c, "owl dusk", &f, Mode::Blended, n, 1);
        assert_eq!(page.records, vec![p.records[n as usize].clone()]);
        assert_eq!(page.total, 3);
    }
    assert!(rank(&c, "owl", &f, Mode::Strict, u64::MAX, 10).too_deep);
    assert!(rank(&c, "!!!", &f, Mode::Blended, 0, 10).records.is_empty());
}
#[test]
fn frozen_evaluation() {
    let dev = fixture("development-grades.json");
    let queries: Value = dev["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| json!({"id":q["query_id"],"text":q["text"]}))
        .collect();
    let mut report = json!({"policy":library::ranking::POLICY,"development":evaluate("development",fixture("records.json"),queries,dev)});
    if std::env::var_os("LIBRARY_RANKING_HOLDOUT").is_some() {
        let marker = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../openspec/changes/add-library-ranking/policy-freeze.json");
        assert!(marker.exists(), "freeze before holdout");
        report["holdout"] = evaluate(
            "holdout",
            fixture("holdout-candidates.json"),
            fixture("holdout-queries.json"),
            fixture("holdout-grades.json"),
        );
    }
    if let Some(path) = std::env::var_os("LIBRARY_RANKING_REPORT") {
        fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    } else {
        eprintln!("{}", serde_json::to_string(&report).unwrap());
    }
}
