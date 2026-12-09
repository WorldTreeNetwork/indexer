//! Ranked title query (design decisions 5 and 6): every analyzed term must
//! match the title or an identifier component, BM25 order with ties by
//! ascending identifier, exact totals, and per-mediatype counts over every
//! match. Filters (a `/v1/search` mediatype, or Torznab category families:
//! `openspec/specs/serve-torznab/spec.md`; decisions 2-4 in
//! `openspec/changes/archive/2026-12-08-update-torznab-ranked/design.md`) never score.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use index_format::Record;
use tantivy::collector::{Collector, Count, SegmentCollector};
use tantivy::columnar::{Column, StrColumn};
use tantivy::query::{
    AllQuery, BooleanQuery, BoostQuery, ConstScoreQuery, EmptyQuery, Occur, Query, TermQuery,
};
use tantivy::schema::IndexRecordOption;
use tantivy::{DocId, Score, Searcher, SegmentOrdinal, SegmentReader, Term};

use super::schema::{self, Fields, QueryTerm, F_ID, F_MEDIATYPE, F_SEQ};
use crate::torznab::{cat_matches, categories, MEDIATYPE_FAMILIES, TV_COLLECTIONS};

/// What a ranked query is restricted to. The same filter selects inside the
/// index (exact totals) and re-checks each hydrated record (the stale rule).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Every match.
    All,
    /// One API mediatype (`""` is unclassified): `/v1/search` `type`.
    Mediatype(String),
    /// Torznab `cat` ids, matched by family (thousand); empty is every match.
    Categories(Vec<u32>),
}

impl Filter {
    /// Whether a hydrated record still satisfies the filter.
    pub fn keeps(&self, r: &Record) -> bool {
        match self {
            Filter::All => true,
            Filter::Mediatype(k) => &r.mediatype == k,
            Filter::Categories(c) => cat_matches(c, &categories(r)),
        }
    }

    /// The non-scoring index clause, or `None` for no restriction.
    fn clause(&self, f: &Fields) -> Option<Box<dyn Query>> {
        let q = match self {
            Filter::All => return None,
            Filter::Categories(c) if c.is_empty() => return None,
            Filter::Mediatype(k) => media(f, schema::media_term(k)),
            Filter::Categories(c) => families_query(f, c),
        };
        Some(Box::new(ConstScoreQuery::new(q, 0.0)))
    }
}

fn media(f: &Fields, term: &str) -> Box<dyn Query> {
    Box::new(TermQuery::new(
        Term::from_field_text(f.mediatype, term),
        IndexRecordOption::Basic,
    ))
}

fn any_of(qs: Vec<Box<dyn Query>>) -> Box<dyn Query> {
    if qs.is_empty() {
        return Box::new(EmptyQuery);
    }
    Box::new(BooleanQuery::new(
        qs.into_iter().map(|q| (Occur::Should, q)).collect(),
    ))
}

/// The records of Torznab family `fam` (a `cat` id divided by 1000), from the
/// table `torznab::categories` maps by. Unknown families match nothing.
fn family_query(f: &Fields, fam: u32) -> Box<dyn Query> {
    match fam {
        5 => {
            let tv = TV_COLLECTIONS
                .iter()
                .map(|c| -> Box<dyn Query> {
                    Box::new(TermQuery::new(
                        Term::from_field_text(f.collections, c),
                        IndexRecordOption::Basic,
                    ))
                })
                .collect();
            Box::new(BooleanQuery::new(vec![
                (Occur::Must, media(f, "movies")),
                (Occur::Must, any_of(tv)),
            ]))
        }
        8 => {
            let mut cl: Vec<(Occur, Box<dyn Query>)> = vec![(Occur::Must, Box::new(AllQuery))];
            for (m, _) in MEDIATYPE_FAMILIES {
                cl.push((Occur::MustNot, media(f, m)));
            }
            Box::new(BooleanQuery::new(cl))
        }
        fam => any_of(
            MEDIATYPE_FAMILIES
                .iter()
                .filter(|(_, k)| *k == fam)
                .map(|(m, _)| media(f, m))
                .collect(),
        ),
    }
}

/// Any of the requested families.
fn families_query(f: &Fields, cats: &[u32]) -> Box<dyn Query> {
    let mut fams: Vec<u32> = cats.iter().map(|c| c / 1000).collect();
    fams.sort_unstable();
    fams.dedup();
    any_of(fams.into_iter().map(|fam| family_query(f, fam)).collect())
}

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

/// Run a ranked query restricted by `filter`. `counts` also aggregates the
/// unfiltered per-mediatype counts (`/v1/search`); without it only the page
/// and the filtered total are collected (Torznab). `offset + limit` past
/// `max_depth` (or overflowing) collects no page but still returns the exact
/// total (and counts).
#[allow(clippy::too_many_arguments)]
pub fn run(
    searcher: &Searcher,
    f: &Fields,
    terms: &[QueryTerm],
    filter: &Filter,
    counts: bool,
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
    let mut aggregated = None;
    match filter.clause(f) {
        None if counts => {
            let (top, c) = searcher.search(base.as_ref(), &(TopById { k }, MediaCounts))?;
            out.total = c.values().sum();
            out.page = page(top, offset, limit);
            aggregated = Some(c);
        }
        None => {
            let (top, total) = searcher.search(base.as_ref(), &(TopById { k }, Count))?;
            out.total = total as u64;
            out.page = page(top, offset, limit);
        }
        Some(clause) => {
            let filtered =
                BooleanQuery::new(vec![(Occur::Must, base.box_clone()), (Occur::Must, clause)]);
            let (top, total) = searcher.search(&filtered, &(TopById { k }, Count))?;
            out.total = total as u64;
            out.page = page(top, offset, limit);
            if counts {
                aggregated = Some(searcher.search(base.as_ref(), &MediaCounts)?);
            }
        }
    }
    out.counts = aggregated
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (schema::media_api(&k).to_string(), v))
        .collect();
    Ok(out)
}

/// Documents in catalogue-edition order: `F_SEQ` descending, then identifier
/// ascending. `terms` are not involved; a title query with no analyzed terms
/// stays in [`run`] and returns nothing. `offset + limit` past `max_depth`
/// collects no page and still returns the exact filtered total.
pub fn run_by_edition(
    searcher: &Searcher,
    f: &Fields,
    filter: &Filter,
    offset: u64,
    limit: u64,
    max_depth: u64,
) -> tantivy::Result<Ranked> {
    let mut out = Ranked::default();
    let end = offset.checked_add(limit).filter(|&e| e <= max_depth);
    out.too_deep = end.is_none();
    let k = end.unwrap_or(0) as usize;
    let query = match filter.clause(f) {
        Some(clause) => clause,
        None => Box::new(AllQuery) as Box<dyn Query>,
    };
    let (top, total) = searcher.search(query.as_ref(), &(TopBySeq { k }, Count))?;
    out.total = total as u64;
    out.page = top
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|(_, id)| id)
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

// ---------------------------------------------------------------- edition order

/// Top `k` by catalogue segment sequence descending, ties by ascending
/// identifier. Ordinals are only comparable inside one Tantivy segment;
/// [`TopBySeq::merge_fruits`] compares the identifier strings.
pub struct TopBySeq {
    pub k: usize,
}

struct EditionHit {
    seq: u64,
    ord: u64,
    doc: DocId,
}

impl PartialEq for EditionHit {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}

impl Eq for EditionHit {}

impl Ord for EditionHit {
    /// "Greater" is worse: an older segment, then a higher identifier.
    fn cmp(&self, o: &Self) -> Ordering {
        o.seq
            .cmp(&self.seq)
            .then(self.ord.cmp(&o.ord))
            .then(self.doc.cmp(&o.doc))
    }
}

impl PartialOrd for EditionHit {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

pub struct EditionSeg {
    k: usize,
    heap: BinaryHeap<EditionHit>,
    seqs: Column<u64>,
    ords: Option<Column<u64>>,
    names: Option<StrColumn>,
}

impl Collector for TopBySeq {
    type Fruit = Vec<(u64, String)>;
    type Child = EditionSeg;

    fn for_segment(&self, _: SegmentOrdinal, r: &SegmentReader) -> tantivy::Result<EditionSeg> {
        let ff = r.fast_fields();
        Ok(EditionSeg {
            k: self.k,
            heap: BinaryHeap::with_capacity(self.k.min(4096)),
            seqs: ff.u64(F_SEQ)?,
            ords: ff.str(F_ID)?.map(|c| c.into_parts().1),
            names: ff.str(F_ID)?,
        })
    }

    fn requires_scoring(&self) -> bool {
        false
    }

    fn merge_fruits(&self, fruits: Vec<Vec<(u64, String)>>) -> tantivy::Result<Self::Fruit> {
        let mut all: Vec<(u64, String)> = fruits.into_iter().flatten().collect();
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        all.truncate(self.k);
        Ok(all)
    }
}

impl SegmentCollector for EditionSeg {
    type Fruit = Vec<(u64, String)>;

    fn collect(&mut self, doc: DocId, _: Score) {
        if self.k == 0 {
            return;
        }
        let seq = self.seqs.first(doc).unwrap_or(0);
        let ord = self
            .ords
            .as_ref()
            .and_then(|c| c.first(doc))
            .unwrap_or(u64::MAX);
        let h = EditionHit { seq, ord, doc };
        if self.heap.len() < self.k {
            self.heap.push(h);
        } else if self.heap.peek().is_some_and(|w| &h < w) {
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
                (h.seq, id)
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use index_format::Record;
    use tantivy::{doc, Index};

    use super::*;
    use crate::torznab::{cat_matches, categories, TV_COLLECTIONS};

    /// Every mediatype of the category table, plus an empty, an unknown and a
    /// differently cased one, each with no collection, a non-TV one, each TV
    /// collection, and a TV collection among others. Titles grow so that
    /// scores differ.
    fn records() -> Vec<Record> {
        let kinds = [
            "movies", "audio", "etree", "software", "texts", "", "data", "Movies",
        ];
        let mut cols: Vec<Vec<String>> = vec![vec![], vec!["feature_films".into()]];
        for c in TV_COLLECTIONS {
            cols.push(vec![c.to_string()]);
        }
        cols.push(vec!["other".into(), TV_COLLECTIONS[2].to_string()]);
        let mut out = Vec::new();
        for k in kinds {
            for c in &cols {
                let n = out.len();
                out.push(Record {
                    identifier: format!("r{n:03}"),
                    infohash: [n as u8; 20],
                    title: format!("shadow {}", "word ".repeat(n % 13)),
                    size: 1,
                    mediatype: k.to_string(),
                    collections: c.clone(),
                });
            }
        }
        out
    }

    fn index(rs: &[Record]) -> (Index, Fields) {
        let index = Index::create_in_ram(schema::schema());
        schema::register(&index).unwrap();
        let f = schema::fields(&index).unwrap();
        let mut w = index.writer_with_num_threads(1, 15_000_000).unwrap();
        for r in rs {
            w.add_document(schema::document(&f, r, 1)).unwrap();
        }
        // An unrelated document so the clauses are not trivially "everything".
        w.add_document(doc!(f.id => "zz", f.title => "unrelated", f.mediatype => "data"))
            .unwrap();
        w.commit().unwrap();
        (index, f)
    }

    fn cat_lists() -> Vec<Vec<u32>> {
        let mut v: Vec<Vec<u32>> = (0..=9).map(|k| vec![k * 1000]).collect();
        v.extend([
            vec![],
            vec![3010],
            vec![5030, 5040],
            vec![2040],
            vec![8999],
            vec![7020, 2000],
            vec![5000, 8000],
            vec![3000, 4000],
            vec![6000, 3000],
            vec![6000],
            vec![42],
            vec![100_000],
        ]);
        v
    }

    #[test]
    fn category_filter_matches_cat_matches_for_every_family() {
        let rs = records();
        let (index, f) = index(&rs);
        let searcher = index.reader().unwrap().searcher();
        let terms = schema::analyze(&index, "shadow");
        let all = run(
            &searcher,
            &f,
            &terms,
            &Filter::All,
            false,
            0,
            1000,
            u64::MAX,
        )
        .unwrap();
        assert_eq!(all.total as usize, rs.len());
        for cats in cat_lists() {
            let filter = Filter::Categories(cats.clone());
            let want: Vec<&str> = rs
                .iter()
                .filter(|r| cat_matches(&cats, &categories(r)))
                .map(|r| r.identifier.as_str())
                .collect();
            for r in &rs {
                assert_eq!(
                    filter.keeps(r),
                    cat_matches(&cats, &categories(r)),
                    "{cats:?} {r:?}"
                );
            }
            let got = run(&searcher, &f, &terms, &filter, false, 0, 1000, u64::MAX).unwrap();
            assert_eq!(got.total as usize, want.len(), "total for {cats:?}");
            assert!(got.counts.is_empty(), "Torznab asks for no counts");
            assert_eq!(
                got.page.iter().map(String::as_str).collect::<BTreeSet<_>>(),
                want.iter().copied().collect::<BTreeSet<_>>(),
                "identifiers for {cats:?}"
            );
            // A filter never changes a score: the filtered order is the
            // unfiltered order restricted to the kept records.
            let sub: Vec<&String> = all
                .page
                .iter()
                .filter(|id| want.contains(&id.as_str()))
                .collect();
            assert_eq!(
                got.page.iter().collect::<Vec<_>>(),
                sub,
                "order for {cats:?}"
            );
        }
        // Every family of the table selects something, and 6000 nothing.
        for fam in [2000, 3000, 4000, 5000, 7000, 8000] {
            let f2 = Filter::Categories(vec![fam]);
            assert!(
                run(&searcher, &f, &terms, &f2, false, 0, 0, 0)
                    .unwrap()
                    .total
                    > 0
            );
        }
    }

    #[test]
    fn counts_only_when_asked() {
        let rs = records();
        let (index, f) = index(&rs);
        let searcher = index.reader().unwrap().searcher();
        let terms = schema::analyze(&index, "shadow");
        let with = run(&searcher, &f, &terms, &Filter::All, true, 0, 5, u64::MAX).unwrap();
        let without = run(&searcher, &f, &terms, &Filter::All, false, 0, 5, u64::MAX).unwrap();
        assert_eq!(with.total, without.total);
        assert_eq!(with.page, without.page);
        assert_eq!(with.counts.values().sum::<u64>(), with.total);
        assert!(without.counts.is_empty());
        let mt = Filter::Mediatype("audio".into());
        let with = run(&searcher, &f, &terms, &mt, true, 0, 5, u64::MAX).unwrap();
        assert_eq!(with.counts.values().sum::<u64>(), rs.len() as u64);
        let unc = Filter::Mediatype(String::new());
        assert!(
            run(&searcher, &f, &terms, &unc, false, 0, 0, 0)
                .unwrap()
                .total
                > 0
        );
    }

    #[test]
    fn depth_is_checked_on_the_sum() {
        let rs = records();
        let (index, f) = index(&rs);
        let searcher = index.reader().unwrap().searcher();
        let terms = schema::analyze(&index, "shadow");
        let cats = Filter::Categories(vec![3010]);
        let r = run(&searcher, &f, &terms, &cats, false, 10, 10, 20).unwrap();
        assert!(!r.too_deep);
        let r = run(&searcher, &f, &terms, &cats, false, 11, 10, 20).unwrap();
        assert!(r.too_deep && r.page.is_empty() && r.total > 0);
        let r = run(&searcher, &f, &terms, &cats, false, u64::MAX, 1, u64::MAX).unwrap();
        assert!(r.too_deep);
    }

    /// Two Tantivy commits, so the tie-break is resolved at merge by the
    /// identifier string. Equal sequences stay in identifier order; a newer
    /// sequence sorts first even when its identifier is last.
    #[test]
    fn edition_order_is_sequence_then_identifier_across_segments() {
        let index = Index::create_in_ram(schema::schema());
        schema::register(&index).unwrap();
        let f = schema::fields(&index).unwrap();
        let doc = |id: &str, seq: u64, mediatype: &str| {
            schema::document(
                &f,
                &Record {
                    identifier: id.into(),
                    infohash: [1; 20],
                    title: id.into(),
                    size: 1,
                    mediatype: mediatype.into(),
                    collections: Vec::new(),
                },
                seq,
            )
        };
        let mut w = index.writer_with_num_threads(1, 15_000_000).unwrap();
        w.set_merge_policy(Box::new(tantivy::indexer::NoMergePolicy));
        w.add_document(doc("m", 1, "audio")).unwrap();
        w.commit().unwrap();
        drop(w);
        let mut w = index.writer_with_num_threads(1, 15_000_000).unwrap();
        w.set_merge_policy(Box::new(tantivy::indexer::NoMergePolicy));
        w.add_document(doc("a", 1, "audio")).unwrap();
        w.add_document(doc("z", 2, "texts")).unwrap();
        w.commit().unwrap();
        let searcher = index.reader().unwrap().searcher();
        assert!(
            searcher.segment_readers().len() > 1,
            "the tie-break has to cross Tantivy segments"
        );
        let got = run_by_edition(&searcher, &f, &Filter::All, 0, 10, u64::MAX).unwrap();
        assert_eq!(got.page, ["z", "a", "m"]);
        assert_eq!(got.total, 3);
        assert!(!got.too_deep);
        let audio = run_by_edition(
            &searcher,
            &f,
            &Filter::Categories(vec![3000]),
            0,
            10,
            u64::MAX,
        )
        .unwrap();
        assert_eq!(audio.page, ["a", "m"]);
        assert_eq!(audio.total, 2);
        let deep = run_by_edition(&searcher, &f, &Filter::All, 2, 2, 3).unwrap();
        assert!(deep.too_deep && deep.page.is_empty() && deep.total == 3);
        let none =
            run_by_edition(&searcher, &f, &Filter::Categories(vec![2000]), 0, 10, 10).unwrap();
        assert_eq!((none.page.len(), none.total), (0, 0));
    }
}
