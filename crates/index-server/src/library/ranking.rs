//! Development-selected library policy. No HTTP routing or exact-lookup changes.
use super::{filter, QueryReader};
use crate::ranked::{
    query::{MediaCounts, TopById},
    schema::QueryTerm,
};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tantivy::{
    collector::Count,
    query::{
        BooleanQuery, BoostQuery, ConstScoreQuery, DisjunctionMaxQuery, Occur, PhraseQuery, Query,
        TermQuery,
    },
    schema::{Field, IndexRecordOption},
    Term,
};
pub const POLICY: &str = "library-ranking/1";
pub const SPARSE_BELOW: u64 = 10;
pub const MAX_TERMS: usize = 16;
pub const MAX_DEPTH: u64 = 10000;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Strict,
    Blended,
}
#[derive(Clone, Debug, Default)]
pub struct Filters {
    pub mediatype: Option<String>,
    pub years: Option<(u16, u16)>,
    pub languages: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Page {
    pub policy: String,
    pub generation: String,
    pub records: Vec<String>,
    pub strong_total: u64,
    pub weak_total: u64,
    pub total: u64,
    pub counts: BTreeMap<String, u64>,
    pub too_deep: bool,
}
fn term(field: Field, value: &str, boost: f32) -> Box<dyn Query> {
    Box::new(BoostQuery::new(
        Box::new(TermQuery::new(
            Term::from_field_text(field, value),
            IndexRecordOption::WithFreqs,
        )),
        boost,
    ))
}
fn all(q: Vec<Box<dyn Query>>) -> Box<dyn Query> {
    Box::new(BooleanQuery::new(
        q.into_iter().map(|q| (Occur::Must, q)).collect(),
    ))
}
fn any(q: Vec<Box<dyn Query>>) -> Box<dyn Query> {
    Box::new(BooleanQuery::new(
        q.into_iter().map(|q| (Occur::Should, q)).collect(),
    ))
}
fn term_group(q: &QueryReader<'_>, t: &QueryTerm) -> Box<dyn Query> {
    let f = q.fields();
    let mut qs = vec![
        term(f.title, &t.title, 5.0),
        term(f.title_plain, &t.ident, 1.0),
        term(f.creator, &t.ident, 4.0),
        term(f.subject, &t.title, 2.0),
        term(f.ident, &t.ident, 0.5),
        term(f.description, &t.title, 0.25),
    ];
    if t.ident.len() == 4 && t.ident.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(year) = t.ident.parse::<u16>() {
            if year > 0 {
                qs.push(Box::new(ConstScoreQuery::new(
                    Box::new(TermQuery::new(
                        Term::from_field_u64(f.year, year.into()),
                        IndexRecordOption::Basic,
                    )),
                    3.0,
                )));
            }
        }
    }
    Box::new(DisjunctionMaxQuery::new(qs))
}
fn bonuses(q: &QueryReader<'_>, terms: &[QueryTerm]) -> Vec<(Occur, Box<dyn Query>)> {
    let f = q.fields();
    let mut out: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    if terms.len() >= 2 {
        for reverse in [false, true] {
            let mut ts: Vec<_> = terms
                .iter()
                .map(|t| Term::from_field_text(f.creator, &t.ident))
                .collect();
            if reverse {
                ts.reverse();
            }
            out.push((
                Occur::Should,
                Box::new(ConstScoreQuery::new(Box::new(PhraseQuery::new(ts)), 20.0)),
            ));
        }
        let mut pairs = Vec::new();
        for (i, a) in terms.iter().enumerate() {
            for (j, b) in terms.iter().enumerate() {
                if i != j {
                    pairs.push(all(vec![
                        term(f.creator, &a.ident, 1.0),
                        term(f.title, &b.title, 1.0),
                    ]));
                }
            }
        }
        out.push((
            Occur::Should,
            Box::new(ConstScoreQuery::new(any(pairs), 12.0)),
        ));
    }
    out
}
/// Strict conjunction vs sparse-only weaker tier. Both tiers are filtered identically.
impl QueryReader<'_> {
    pub fn rank(
        &self,
        text: &str,
        filters: &Filters,
        mode: Mode,
        offset: u64,
        limit: u64,
    ) -> Result<Page> {
        if text.len() > 4096 {
            bail!("library query byte bound");
        }
        if filters.languages.iter().any(|s| s.len() > 128)
            || filters.mediatype.as_ref().is_some_and(|s| s.len() > 128)
        {
            bail!("library filter byte bound");
        }
        let terms = self.analyze(text);
        if terms.len() > MAX_TERMS {
            bail!("library query exceeds 16 analyzed terms");
        }
        if filters.languages.len() > 32 {
            bail!("library language filter bound");
        }
        if filters.years.is_some_and(|(a, b)| a > b) {
            bail!("invalid library year range");
        }
        let end = offset.checked_add(limit).filter(|n| *n <= MAX_DEPTH);
        let mut out = Page {
            policy: POLICY.into(),
            generation: self.inner.generation().into(),
            records: vec![],
            strong_total: 0,
            weak_total: 0,
            total: 0,
            counts: BTreeMap::new(),
            too_deep: end.is_none(),
        };
        if terms.is_empty() {
            return Ok(out);
        }
        let strict = all(terms.iter().map(|t| term_group(self, t)).collect());
        let constrain = || {
            filter(
                self.fields(),
                filters.mediatype.as_deref(),
                filters.years,
                &filters.languages,
            )
        };
        let scored = |base: Box<dyn Query>| {
            let mut clauses = vec![(Occur::Must, base), (Occur::Must, constrain())];
            clauses.extend(bonuses(self, &terms));
            BooleanQuery::new(clauses)
        };
        let strong = scored(strict.box_clone());
        out.strong_total = self.searcher().search(&strong, &Count)? as u64;
        let weak = if mode == Mode::Blended && out.strong_total < SPARSE_BELOW && terms.len() > 1 {
            let partial = BooleanQuery::with_minimum_required_clauses(
                terms
                    .iter()
                    .map(|t| (Occur::Should, term_group(self, t)))
                    .collect(),
                terms.len().div_ceil(2),
            );
            let without = BooleanQuery::new(vec![
                (Occur::Must, Box::new(partial)),
                (Occur::MustNot, strict.box_clone()),
            ]);
            Some(scored(Box::new(without)))
        } else {
            None
        };
        let mut counts = self.searcher().search(&strong, &MediaCounts)?;
        if let Some(weak) = &weak {
            out.weak_total = self.searcher().search(weak, &Count)? as u64;
            for (m, n) in self.searcher().search(weak, &MediaCounts)? {
                *counts.entry(m).or_default() += n;
            }
        }
        out.total = out.strong_total + out.weak_total;
        out.counts = counts
            .into_iter()
            .map(|(m, n)| (crate::ranked::schema::media_api(&m).into(), n))
            .collect();
        if let Some(end) = end {
            let k = end as usize;
            let mut ordered: Vec<String> = self
                .searcher()
                .search(&strong, &TopById { k })?
                .into_iter()
                .map(|(_, id)| id)
                .collect();
            if out.strong_total < end {
                if let Some(weak) = weak {
                    let weak_k = (end - out.strong_total) as usize;
                    ordered.extend(
                        self.searcher()
                            .search(&weak, &TopById { k: weak_k })?
                            .into_iter()
                            .map(|(_, id)| id),
                    );
                }
            }
            out.records = ordered
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .collect();
        }
        Ok(out)
    }
}
