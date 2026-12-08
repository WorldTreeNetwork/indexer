//! Ranked title query (design decisions 5 and 6): every analyzed term must
//! match the title or an identifier component, BM25 order with ties by
//! ascending identifier, exact totals, and per-mediatype counts over every
//! match.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use tantivy::collector::{Collector, Count, SegmentCollector};
use tantivy::columnar::{Column, StrColumn};
use tantivy::query::{BooleanQuery, BoostQuery, ConstScoreQuery, Occur, Query, TermQuery};
use tantivy::schema::IndexRecordOption;
use tantivy::{DocId, Score, Searcher, SegmentOrdinal, SegmentReader, Term};

use super::schema::{self, Fields, QueryTerm, F_ID, F_MEDIATYPE};

/// Result of one ranked query against one index state.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Ranked {
    /// Identifiers of the requested page, best first.
    pub page: Vec<String>,
    /// Matches (with the `type` filter when given).
    pub total: u64,
    /// Matches per API mediatype (`""` is unclassified), unfiltered.
    pub counts: BTreeMap<String, u64>,
    /// `offset + limit` exceeded the depth bound: no page was collected.
    pub too_deep: bool,
}

/// The conjunction of `terms`: each must match the title or the identifier.
pub fn build_query(f: &Fields, terms: &[QueryTerm]) -> Box<dyn Query> {
    let clauses = terms
        .iter()
        .map(|t| {
            let title: Box<dyn Query> = Box::new(TermQuery::new(
                Term::from_field_text(f.title, &t.title),
                IndexRecordOption::WithFreqs,
            ));
            let ident: Box<dyn Query> = Box::new(BoostQuery::new(
                Box::new(TermQuery::new(
                    Term::from_field_text(f.ident, &t.ident),
                    IndexRecordOption::WithFreqs,
                )),
                schema::IDENT_BOOST,
            ));
            let either: Box<dyn Query> = Box::new(BooleanQuery::new(vec![
                (Occur::Should, title),
                (Occur::Should, ident),
            ]));
            (Occur::Must, either)
        })
        .collect();
    Box::new(BooleanQuery::new(clauses))
}

/// Run a ranked query. `kind` is the API mediatype filter (`Some("")` is
/// unclassified). `offset + limit` past `max_depth` (or overflowing) collects
/// no page but still returns the exact total and counts.
pub fn run(
    searcher: &Searcher,
    f: &Fields,
    terms: &[QueryTerm],
    kind: Option<&str>,
    offset: u64,
    limit: u64,
    max_depth: u64,
) -> tantivy::Result<Ranked> {
    let mut out = Ranked::default();
    if terms.is_empty() {
        return Ok(out);
    }
    let base = build_query(f, terms);
    let end = offset.checked_add(limit).filter(|&e| e <= max_depth);
    out.too_deep = end.is_none();
    let k = end.unwrap_or(0) as usize;
    let counts;
    match kind {
        None => {
            let (top, c) = searcher.search(base.as_ref(), &(TopById { k }, MediaCounts))?;
            counts = c;
            out.total = counts.values().sum();
            out.page = page(top, offset, limit);
        }
        Some(kind) => {
            let filter: Box<dyn Query> = Box::new(ConstScoreQuery::new(
                Box::new(TermQuery::new(
                    Term::from_field_text(f.mediatype, schema::media_term(kind)),
                    IndexRecordOption::Basic,
                )),
                0.0,
            ));
            let filtered =
                BooleanQuery::new(vec![(Occur::Must, base.box_clone()), (Occur::Must, filter)]);
            let (top, total) = searcher.search(&filtered, &(TopById { k }, Count))?;
            out.total = total as u64;
            out.page = page(top, offset, limit);
            counts = searcher.search(base.as_ref(), &MediaCounts)?;
        }
    }
    out.counts = counts
        .into_iter()
        .map(|(k, v)| (schema::media_api(&k).to_string(), v))
        .collect();
    Ok(out)
}

fn page(top: Vec<(Score, String)>, offset: u64, limit: u64) -> Vec<String> {
    top.into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|(_, id)| id)
        .collect()
}

// ---------------------------------------------------------------- top k

/// Top `k` by score, ties by ascending identifier. Within a segment the `id`
/// fast field's term ordinals follow identifier order, so segments compare
/// ordinals and only the kept hits are turned into strings.
pub struct TopById {
    pub k: usize,
}

struct Hit {
    score: Score,
    ord: u64,
    doc: DocId,
}

impl PartialEq for Hit {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}

impl Eq for Hit {}

impl Ord for Hit {
    /// "Greater" is worse: lower score, then higher identifier.
    fn cmp(&self, o: &Self) -> Ordering {
        o.score
            .total_cmp(&self.score)
            .then(self.ord.cmp(&o.ord))
            .then(self.doc.cmp(&o.doc))
    }
}

impl PartialOrd for Hit {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

pub struct TopSeg {
    k: usize,
    heap: BinaryHeap<Hit>,
    ords: Option<Column<u64>>,
    names: Option<StrColumn>,
}

impl Collector for TopById {
    type Fruit = Vec<(Score, String)>;
    type Child = TopSeg;

    fn for_segment(&self, _: SegmentOrdinal, r: &SegmentReader) -> tantivy::Result<TopSeg> {
        let ff = r.fast_fields();
        Ok(TopSeg {
            k: self.k,
            heap: BinaryHeap::with_capacity(self.k.min(4096)),
            ords: ff.str(F_ID)?.map(|c| c.into_parts().1),
            names: ff.str(F_ID)?,
        })
    }

    fn requires_scoring(&self) -> bool {
        true
    }

    fn merge_fruits(&self, fruits: Vec<Vec<(Score, String)>>) -> tantivy::Result<Self::Fruit> {
        let mut all: Vec<(Score, String)> = fruits.into_iter().flatten().collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        all.truncate(self.k);
        Ok(all)
    }
}

impl SegmentCollector for TopSeg {
    type Fruit = Vec<(Score, String)>;

    fn collect(&mut self, doc: DocId, score: Score) {
        if self.k == 0 {
            return;
        }
        let ord = self
            .ords
            .as_ref()
            .and_then(|c| c.first(doc))
            .unwrap_or(u64::MAX);
        let h = Hit { score, ord, doc };
        if self.heap.len() < self.k {
            self.heap.push(h);
        } else if self.heap.peek().is_some_and(|w| h < *w) {
            self.heap.pop();
            self.heap.push(h);
        }
    }

    fn harvest(self) -> Self::Fruit {
        let mut buf = String::new();
        self.heap
            .into_vec()
            .into_iter()
            .map(|h| {
                let id = match &self.names {
                    Some(n) if n.ord_to_str(h.ord, &mut buf).unwrap_or(false) => buf.clone(),
                    _ => String::new(),
                };
                (h.score, id)
            })
            .collect()
    }
}

// ---------------------------------------------------------------- mediatype counts

/// Matches per indexed mediatype term, over every match.
pub struct MediaCounts;

pub struct MediaSeg {
    ords: Option<Column<u64>>,
    names: Option<StrColumn>,
    counts: Vec<u64>,
}

impl Collector for MediaCounts {
    type Fruit = HashMap<String, u64>;
    type Child = MediaSeg;

    fn for_segment(&self, _: SegmentOrdinal, r: &SegmentReader) -> tantivy::Result<MediaSeg> {
        let ff = r.fast_fields();
        let names = ff.str(F_MEDIATYPE)?;
        let n = names.as_ref().map_or(0, |c| c.dictionary().num_terms());
        Ok(MediaSeg {
            ords: ff.str(F_MEDIATYPE)?.map(|c| c.into_parts().1),
            names,
            counts: vec![0; n],
        })
    }

    fn requires_scoring(&self) -> bool {
        false
    }

    fn merge_fruits(&self, fruits: Vec<HashMap<String, u64>>) -> tantivy::Result<Self::Fruit> {
        let mut m = HashMap::new();
        for f in fruits {
            for (k, v) in f {
                *m.entry(k).or_insert(0) += v;
            }
        }
        Ok(m)
    }
}

impl SegmentCollector for MediaSeg {
    type Fruit = HashMap<String, u64>;

    fn collect(&mut self, doc: DocId, _: Score) {
        if let Some(o) = self.ords.as_ref().and_then(|c| c.first(doc)) {
            if let Some(c) = self.counts.get_mut(o as usize) {
                *c += 1;
            }
        }
    }

    fn harvest(self) -> Self::Fruit {
        let mut out = HashMap::new();
        let Some(names) = &self.names else {
            return out;
        };
        let mut buf = String::new();
        for (o, &c) in self.counts.iter().enumerate() {
            if c > 0 && names.ord_to_str(o as u64, &mut buf).unwrap_or(false) {
                out.insert(buf.clone(), c);
            }
        }
        out
    }
}
