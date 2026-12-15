//! Non-scoring bounded distributions; selection parity is checked against frozen rank.
use super::{
    http::{FilterEcho, Parameters},
    ranking::{MAX_TERMS, SPARSE_BELOW},
    QueryReader,
};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};
use tantivy::{
    collector::{Collector, SegmentCollector},
    query::{BooleanQuery, EmptyQuery, Occur, Query, TermQuery, Weight},
    schema::IndexRecordOption,
    DocId, DocSet, Score, SegmentReader, Term, TERMINATED,
};
const STOP: &str = "library-facet-limit";
pub const DEFAULT_MAX_DOCS: u64 = 1_000_000;
#[derive(Clone, Debug, Default)]
struct Distribution {
    n: u64,
    language_unknown: u64,
    year_unknown: u64,
    languages: BTreeMap<String, u64>,
    years: BTreeMap<u64, u64>,
}
impl Distribution {
    fn add(&mut self, other: Self) {
        self.n += other.n;
        self.language_unknown += other.language_unknown;
        self.year_unknown += other.year_unknown;
        for (k, n) in other.languages {
            *self.languages.entry(k).or_default() += n;
        }
        for (k, n) in other.years {
            *self.years.entry(k).or_default() += n;
        }
    }
}
struct Sink;
impl SegmentCollector for Sink {
    type Fruit = Distribution;
    fn collect(&mut self, _: DocId, _: Score) {}
    fn harvest(self) -> Distribution {
        Distribution::default()
    }
}
type BaseData = Option<(Distribution, u64, u64)>;
struct Pass {
    limit: u64,
    seen: AtomicU64,
}
impl Collector for Pass {
    type Fruit = Distribution;
    type Child = Sink;
    fn for_segment(&self, _: u32, _: &SegmentReader) -> tantivy::Result<Sink> {
        Ok(Sink)
    }
    fn requires_scoring(&self) -> bool {
        false
    }
    fn merge_fruits(&self, fruits: Vec<Distribution>) -> tantivy::Result<Distribution> {
        let mut out = Distribution::default();
        for f in fruits {
            out.add(f);
        }
        Ok(out)
    }
    fn collect_segment(
        &self,
        weight: &dyn Weight,
        _: u32,
        reader: &SegmentReader,
    ) -> tantivy::Result<Distribution> {
        let mut scorer = weight.scorer(reader, 1.0)?;
        let ff = reader.fast_fields();
        let languages = ff.str("language")?;
        let years = ff.column_opt::<u64>("year")?;
        let mut out = Distribution::default();
        let mut text = String::new();
        while scorer.doc() != TERMINATED {
            let doc = scorer.doc();
            if reader
                .alive_bitset()
                .is_none_or(|alive| alive.is_alive(doc))
            {
                if self.seen.fetch_add(1, Ordering::Relaxed) >= self.limit {
                    return Err(tantivy::TantivyError::InvalidArgument(STOP.into()));
                }
                out.n += 1;
                let mut known = false;
                if let Some(column) = &languages {
                    for ord in column.term_ords(doc) {
                        text.clear();
                        if !column.ord_to_str(ord, &mut text)? {
                            return Err(tantivy::TantivyError::InvalidArgument(
                                "invalid language ordinal".into(),
                            ));
                        }
                        *out.languages.entry(text.clone()).or_default() += 1;
                        known = true;
                    }
                }
                if !known {
                    out.language_unknown += 1;
                }
                if let Some(y) = years
                    .as_ref()
                    .and_then(|column| column.values_for_doc(doc).next())
                {
                    if !(1..=9999).contains(&y) {
                        return Err(tantivy::TantivyError::InvalidArgument(
                            "invalid indexed year".into(),
                        ));
                    }
                    *out.years.entry(y).or_default() += 1;
                } else {
                    out.year_unknown += 1;
                }
            }
            scorer.advance();
        }
        Ok(out)
    }
}
fn any(qs: Vec<Box<dyn Query>>) -> Box<dyn Query> {
    Box::new(BooleanQuery::new(
        qs.into_iter().map(|q| (Occur::Should, q)).collect(),
    ))
}
fn group(q: &QueryReader<'_>, term: &crate::ranked::schema::QueryTerm) -> Box<dyn Query> {
    let f = q.fields();
    let mut queries: Vec<Box<dyn Query>> = [
        (f.title, &term.title),
        (f.title_plain, &term.ident),
        (f.creator, &term.ident),
        (f.subject, &term.title),
        (f.ident, &term.ident),
        (f.description, &term.title),
    ]
    .into_iter()
    .map(|(field, text)| {
        Box::new(TermQuery::new(
            Term::from_field_text(field, text),
            IndexRecordOption::Basic,
        )) as Box<dyn Query>
    })
    .collect();
    if term.ident.len() == 4 && term.ident.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(year) = term.ident.parse::<u16>() {
            if year > 0 {
                queries.push(Box::new(TermQuery::new(
                    Term::from_field_u64(f.year, year.into()),
                    IndexRecordOption::Basic,
                )));
            }
        }
    }
    any(queries)
}
fn selected(
    q: &QueryReader<'_>,
    text: &str,
    scope: &FilterEcho,
) -> (Box<dyn Query>, Option<Box<dyn Query>>) {
    let terms = q.analyze(text);
    if terms.is_empty() {
        return (Box::new(EmptyQuery), None);
    }
    let strict: Box<dyn Query> = Box::new(BooleanQuery::new(
        terms.iter().map(|t| (Occur::Must, group(q, t))).collect(),
    ));
    let filter = || {
        super::filter(
            q.fields(),
            scope.kind.as_deref(),
            scope.year.as_ref().map(|y| (y.min, y.max)),
            &scope.languages,
        )
    };
    let strong: Box<dyn Query> = Box::new(BooleanQuery::new(vec![
        (Occur::Must, strict.box_clone()),
        (Occur::Must, filter()),
    ]));
    let weak = if terms.len() > 1 {
        Some(Box::new(BooleanQuery::new(vec![
            (
                Occur::Must,
                Box::new(BooleanQuery::with_minimum_required_clauses(
                    terms.iter().map(|t| (Occur::Should, group(q, t))).collect(),
                    terms.len().div_ceil(2),
                )),
            ),
            (Occur::MustNot, strict),
            (Occur::Must, filter()),
        ])) as Box<dyn Query>)
    } else {
        None
    };
    (strong, weak)
}
fn pass(q: &QueryReader<'_>, query: &dyn Query, limit: u64) -> Result<Option<Distribution>> {
    match q.searcher().search(
        query,
        &Pass {
            limit,
            seen: AtomicU64::new(0),
        },
    ) {
        Ok(v) => Ok(Some(v)),
        Err(tantivy::TantivyError::InvalidArgument(s)) if s == STOP => Ok(None),
        Err(e) => Err(e.into()),
    }
}
impl QueryReader<'_> {
    pub fn facets(
        &self,
        text: &str,
        params: &Parameters,
        requested: &[String],
        limit: u64,
        expected: (u64, u64),
    ) -> Result<Value> {
        if self.analyze(text).len() > MAX_TERMS {
            bail!("facet term bound");
        }
        let mut result = serde_json::Map::new();
        result.insert("limit".into(), json!(limit));
        let mut cached: Vec<(FilterEcho, BaseData)> = Vec::new();
        for name in requested {
            let mut scope = params.filters.clone();
            match name.as_str() {
                "language" => scope.languages.clear(),
                "year" => scope.year = None,
                _ => bail!("invalid facet name"),
            };
            let current = scope == params.filters;
            let data = if current && (expected.0 > limit || expected.1 > limit) {
                None
            } else if let Some((_, data)) = cached.iter().find(|(s, _)| s == &scope) {
                data.clone()
            } else {
                let (strong, weak) = selected(self, text, &scope);
                let data = if let Some(mut dist) = pass(self, strong.as_ref(), limit)? {
                    let strong_total = dist.n;
                    let weak = if strong_total < SPARSE_BELOW {
                        weak
                    } else {
                        None
                    };
                    if let Some(weak) = weak {
                        if let Some(w) = pass(self, weak.as_ref(), limit)? {
                            let weak_total = w.n;
                            dist.add(w);
                            Some((dist, strong_total, weak_total))
                        } else {
                            None
                        }
                    } else {
                        Some((dist, strong_total, 0))
                    }
                } else {
                    None
                };
                cached.push((scope.clone(), data.clone()));
                data
            };
            let Some((dist, strong_total, weak_total)) = data else {
                result.insert(name.clone(), Value::Null);
                continue;
            };
            if current && (strong_total, weak_total) != expected {
                bail!("library facet parity");
            }
            let value = if name == "language" {
                let mut values: Vec<_> = dist.languages.into_iter().collect();
                values.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                json!({"scope":scope,"strong_total":strong_total,"weak_total":weak_total,"unknown":dist.language_unknown,"values":values.into_iter().map(|(code,count)|json!({"code":code,"count":count})).collect::<Vec<_>>()})
            } else {
                let min = dist.years.keys().next().copied();
                let max = dist.years.keys().next_back().copied();
                let mut buckets = BTreeMap::<u64, u64>::new();
                for (year, n) in dist.years {
                    *buckets.entry(year / 10 * 10).or_default() += n;
                }
                json!({"scope":scope,"strong_total":strong_total,"weak_total":weak_total,"unknown":dist.year_unknown,"min":min,"max":max,"buckets":buckets.into_iter().map(|(lo,count)|json!({"min":lo.max(1),"max":(lo+9).min(9999),"count":count})).collect::<Vec<_>>()})
            };
            result.insert(name.clone(), value);
        }
        Ok(Value::Object(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_collector_stops_across_multiple_segments() {
        let d = tempfile::tempdir().unwrap();
        let mut index =
            tantivy::Index::create_in_dir(d.path(), crate::library::schema::schema()).unwrap();
        crate::ranked::schema::register(&index).unwrap();
        index.set_multithread_executor(4).unwrap();
        let f = crate::library::schema::fields(&index).unwrap();
        let mut writer: tantivy::IndexWriter =
            index.writer_with_num_threads(1, 15_000_000).unwrap();
        writer.set_merge_policy(Box::new(tantivy::merge_policy::NoMergePolicy));
        for segment in 0..4 {
            for n in 0..75 {
                let mut doc = tantivy::TantivyDocument::default();
                doc.add_text(f.id, format!("id-{segment}-{n}"));
                if segment % 2 == 0 {
                    doc.add_text(f.language, "fr");
                    doc.add_text(f.language, "en");
                }
                if segment % 2 == 0 && n % 2 == 0 {
                    doc.add_u64(f.year, 1979);
                }
                writer.add_document(doc).unwrap();
            }
            writer.commit().unwrap();
        }
        writer.wait_merging_threads().unwrap();
        let reader = index.reader().unwrap();
        let searcher = reader.searcher();
        assert_eq!(searcher.segment_readers().len(), 4);
        for limit in [0, 299, 300, 301] {
            let collector = Pass {
                limit,
                seen: AtomicU64::new(0),
            };
            let result = searcher.search(&tantivy::query::AllQuery, &collector);
            if limit < 300 {
                assert!(
                    matches!(result,Err(tantivy::TantivyError::InvalidArgument(ref s))if s==STOP)
                );
                assert!(collector.seen.load(Ordering::Relaxed) <= limit + 4);
            } else {
                let got = result.unwrap();
                assert_eq!(got.n, 300);
                assert_eq!(got.languages.get("fr"), Some(&150));
                assert_eq!(got.language_unknown, 150);
                assert_eq!(got.year_unknown, 224);
            }
        }
    }
}
