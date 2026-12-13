//! Offline title-only baseline. Judgments and metadata never enter the index.
mod common;
use common::*;
use index_server::search::SearchJson;
use index_server::testing::{test_key, Fixture};
use index_server::{start, Config};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct Document {
    id: String,
    title: String,
    mediatype: Option<String>,
}
#[derive(Deserialize)]
struct Query {
    id: String,
    text: String,
}
#[derive(Deserialize)]
struct Grade {
    candidate_id: String,
    grade: u8,
}
#[derive(Deserialize)]
struct Judgment {
    query_id: String,
    intent: String,
    grades: Vec<Grade>,
}
#[derive(Deserialize)]
struct Judgments {
    queries: Vec<Judgment>,
}
#[derive(Default)]
struct Aggregate {
    n: usize,
    binary_n: usize,
    graded_n: usize,
    rr: f64,
    ndcg: f64,
    recall: f64,
    zeros: usize,
    no_match: usize,
    abstained: usize,
}

fn metrics(hits: &[String], grades: &[Grade]) -> (Option<f64>, Option<f64>, Option<f64>) {
    let grade = |id: &str| {
        grades
            .iter()
            .find(|g| g.candidate_id == id)
            .map_or(0, |g| g.grade)
    };
    let relevant = grades.iter().filter(|g| g.grade >= 2).count();
    let rr = hits
        .iter()
        .take(10)
        .position(|id| grade(id) >= 2)
        .map_or(0., |i| 1. / (i + 1) as f64);
    let recall =
        hits.iter().take(10).filter(|id| grade(id) >= 2).count() as f64 / relevant.max(1) as f64;
    let dcg = |gs: Vec<u8>| {
        gs.iter()
            .take(10)
            .enumerate()
            .map(|(i, g)| ((1u32 << g) - 1) as f64 / ((i + 2) as f64).log2())
            .sum::<f64>()
    };
    let mut ideal: Vec<_> = grades.iter().map(|g| g.grade).collect();
    ideal.sort_by(|a, b| b.cmp(a));
    let idcg = dcg(ideal);
    (
        (relevant > 0).then_some(rr),
        (idcg > 0.).then(|| dcg(hits.iter().map(|id| grade(id)).collect()) / idcg),
        (relevant > 0).then_some(recall),
    )
}

async fn evaluate(split: &str, documents: &str, queries: Vec<Query>, judgments: Judgments) {
    let docs: Vec<Document> = serde_json::from_str(documents).unwrap();
    let ids: BTreeSet<_> = docs.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids.len(), docs.len());
    assert_eq!(queries.len(), judgments.queries.len());
    assert_eq!(
        queries.iter().map(|q| &q.id).collect::<BTreeSet<_>>(),
        judgments.queries.iter().map(|j| &j.query_id).collect()
    );
    for j in &judgments.queries {
        assert_eq!(
            j.grades.len(),
            j.grades
                .iter()
                .map(|g| &g.candidate_id)
                .collect::<BTreeSet<_>>()
                .len()
        );
        for g in &j.grades {
            assert!((1..=3).contains(&g.grade) && ids.contains(g.candidate_id.as_str()));
        }
    }
    let mut records: Vec<_> = docs
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut r = record(&d.id, u8::try_from(i + 1).unwrap(), &d.title);
            r.mediatype = d.mediatype.clone().unwrap_or_else(|| "texts".into());
            r
        })
        .collect();
    records.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    let dir = tempfile::tempdir().unwrap();
    let fixture = Fixture::create(dir.path(), test_key(11), CS, 1000, live(records)).unwrap();
    let mut cfg = Config::new(&fixture.dir, fixture.public_key());
    cfg.reload_interval = None;
    cfg.reload_on_sighup = false;
    cfg.search = search_cfg();
    let server = start(cfg).await.unwrap();
    wait_ranked(&server, 1).await;
    let client = reqwest::Client::new();
    let mut groups: BTreeMap<String, Aggregate> = BTreeMap::new();
    for q in queries {
        let j = judgments
            .queries
            .iter()
            .find(|j| j.query_id == q.id)
            .unwrap();
        let page = client
            .get(url(&server, "/v1/search"))
            .query(&[("q", q.text.as_str()), ("limit", "10")])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<SearchJson>()
            .await
            .unwrap();
        assert_eq!(page.truncated, None);
        let hits: Vec<_> = page.records.iter().map(|r| r.identifier.clone()).collect();
        assert_eq!(hits.len(), hits.iter().collect::<BTreeSet<_>>().len());
        let (rr, ndcg, recall) = metrics(&hits, &j.grades);
        let ranks: Vec<_> = j
            .grades
            .iter()
            .map(|g| {
                (
                    &g.candidate_id,
                    g.grade,
                    hits.iter()
                        .position(|id| id == &g.candidate_id)
                        .map(|i| i + 1),
                )
            })
            .collect();
        eprintln!("{split} {} intent={} ranks={ranks:?} rr10={rr:?} ndcg10={ndcg:?} recall10={recall:?} zero={}",q.id,j.intent,hits.is_empty());
        for key in ["ALL", j.intent.as_str()] {
            let a = groups.entry(key.into()).or_default();
            a.n += 1;
            a.zeros += usize::from(hits.is_empty());
            if let Some(v) = rr {
                a.binary_n += 1;
                a.rr += v;
                a.recall += recall.unwrap();
            }
            if let Some(v) = ndcg {
                a.graded_n += 1;
                a.ndcg += v;
            }
            if j.grades.is_empty() {
                a.no_match += 1;
                a.abstained += usize::from(hits.is_empty());
            }
        }
    }
    for (intent, a) in groups {
        let mean = |sum: f64, n: usize| {
            if n == 0 {
                "NA".into()
            } else {
                format!("{:.6}", sum / n as f64)
            }
        };
        eprintln!("{split} {intent} n={} binary_n={} graded_n={} MRR@10={} nDCG@10={} recall@10={} zero_rate={} no_match_abstain={}/{}",a.n,a.binary_n,a.graded_n,mean(a.rr,a.binary_n),mean(a.ndcg,a.graded_n),mean(a.recall,a.binary_n),mean(a.zeros as f64,a.n),a.abstained,a.no_match);
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn frozen_library_baseline() {
    let dev: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/library-search/development-grades.json"
    ))
    .unwrap();
    let queries = dev["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| Query {
            id: q["query_id"].as_str().unwrap().into(),
            text: q["text"].as_str().unwrap().into(),
        })
        .collect();
    evaluate(
        "development",
        include_str!("fixtures/library-search/records.json"),
        queries,
        serde_json::from_value(dev).unwrap(),
    )
    .await;
    evaluate(
        "holdout",
        include_str!("fixtures/library-search/holdout-candidates.json"),
        serde_json::from_str(include_str!("fixtures/library-search/holdout-queries.json")).unwrap(),
        serde_json::from_str(include_str!("fixtures/library-search/holdout-grades.json")).unwrap(),
    )
    .await;
}

#[test]
fn graded_metric_hand_calculation() {
    let gs = vec![
        Grade {
            candidate_id: "ideal".into(),
            grade: 3,
        },
        Grade {
            candidate_id: "weak".into(),
            grade: 1,
        },
    ];
    let (rr, ndcg, recall) = metrics(&["weak".into(), "ideal".into()], &gs);
    assert_eq!(rr, Some(0.5));
    assert_eq!(recall, Some(1.));
    let expected = (1. + 7. / 3f64.log2()) / (7. + 1. / 3f64.log2());
    assert!((ndcg.unwrap() - expected).abs() < 1e-12);
    assert_eq!(metrics(&[], &[]), (None, None, None));
    assert_eq!(metrics(&[], &gs), (Some(0.), Some(0.), Some(0.)));
}
