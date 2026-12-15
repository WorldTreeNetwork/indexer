//! Optional unsigned combined index. All query access checks compatibility and lag.
pub mod facets;
pub mod http;
pub mod ranking;
pub mod schema;
mod store;
mod worker;
use crate::state::Snapshot;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
pub use store::{Counts, Payload, Stage};
use tantivy::{
    collector::Count,
    query::{AllQuery, BooleanQuery, ConstScoreQuery, Occur, Query, RangeQuery, TermQuery},
    schema::Value,
    DocAddress, Index, Searcher, TantivyDocument, Term,
};
pub use worker::{spawn, tick};
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub description: bool,
    pub index_threads: usize,
    pub search_threads: usize,
    pub heap_bytes: usize,
    pub max_bytes: u64,
    pub max_lag_secs: u64,
    pub rebuild_secs: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            description: false,
            index_threads: 1,
            search_threads: 1,
            heap_bytes: 50_000_000,
            max_bytes: 0,
            max_lag_secs: 0,
            rebuild_secs: 30,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Config {
    pub facet_max_docs: u64,
    pub source: Option<PathBuf>,
    pub dir: Option<PathBuf>,
    pub settings: Settings,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            source: None,
            dir: None,
            settings: Settings::default(),
            facet_max_docs: facets::DEFAULT_MAX_DOCS,
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.source.is_some() {
            let s = &self.settings;
            if s.max_bytes == 0
                || s.max_lag_secs == 0
                || s.rebuild_secs == 0
                || !(1..=8).contains(&s.index_threads)
                || !(1..=8).contains(&s.search_threads)
                || s.heap_bytes < 15_000_000 * s.index_threads
                || s.heap_bytes > 8_000_000_000
            {
                bail!("library requires finite positive byte/lag/rebuild bounds and valid thread/heap limits");
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, clap::Args, Default)]
pub struct Args {
    #[arg(long)]
    pub library: Option<PathBuf>,
    #[arg(long,default_value_t=facets::DEFAULT_MAX_DOCS)]
    pub library_facet_max_docs: u64,
    #[arg(long)]
    pub library_index_dir: Option<PathBuf>,
    #[arg(long,default_value="off",value_parser=["on","off"])]
    pub library_description: String,
    #[arg(long)]
    pub library_index_max_bytes: Option<u64>,
    #[arg(long)]
    pub library_max_lag_secs: Option<u64>,
    #[arg(long, default_value_t = 30)]
    pub library_rebuild_secs: u64,
    #[arg(long, default_value_t = 1)]
    pub library_index_threads: usize,
    #[arg(long, default_value_t = 1)]
    pub library_search_threads: usize,
    #[arg(long, default_value_t = 50)]
    pub library_writer_heap: usize,
}
impl Args {
    pub fn config(&self) -> Result<Config> {
        let c = Config {
            facet_max_docs: self.library_facet_max_docs,
            source: self.library.clone(),
            dir: self.library_index_dir.clone(),
            settings: Settings {
                description: self.library_description == "on",
                index_threads: self.library_index_threads,
                search_threads: self.library_search_threads,
                heap_bytes: self
                    .library_writer_heap
                    .checked_mul(1_000_000)
                    .ok_or_else(|| anyhow::anyhow!("library heap overflow"))?,
                max_bytes: self.library_index_max_bytes.unwrap_or(0),
                max_lag_secs: self.library_max_lag_secs.unwrap_or(0),
                rebuild_secs: self.library_rebuild_secs,
            },
        };
        c.validate()?;
        Ok(c)
    }
}
#[derive(Clone, Default)]
pub(crate) struct SourceState {
    pub head: Option<library_format::Head>,
    pub failed: bool,
    pub conflict: bool,
    /// Identity of the head and snapshot file that `head` was fully verified from.
    pub verified: Option<worker::Stamp>,
}
pub struct Runtime {
    pub cfg: Config,
    pub root: PathBuf,
    pub(crate) source: Arc<Mutex<SourceState>>,
    pub(crate) work: Mutex<worker::Work>,
}
impl Runtime {
    pub fn new(cfg: Config, data: &Path, title_dir: &Path) -> Result<Self> {
        cfg.validate()?;
        let root = cfg
            .dir
            .clone()
            .unwrap_or_else(|| data.join("library-index"));
        if let Some(source) = &cfg.source {
            let segments = data.join("segments");
            for other in [source.as_path(), title_dir, segments.as_path()] {
                let a = absolute(&root)?;
                let b = absolute(other)?;
                if a.starts_with(&b) || b.starts_with(&a) {
                    bail!("library index directory overlaps source/title index");
                }
            }
        }
        Ok(Self {
            cfg,
            root,
            source: Arc::new(Mutex::new(SourceState::default())),
            work: Mutex::new(worker::Work::default()),
        })
    }
    pub fn enabled(&self) -> bool {
        self.cfg.source.is_some()
    }
    pub fn source_failed(&self) -> bool {
        self.source.lock().unwrap_or_else(|e| e.into_inner()).failed
    }
}
fn absolute(p: &Path) -> Result<PathBuf> {
    if p.exists() {
        return Ok(p.canonicalize()?);
    }
    let parent = p.parent().unwrap_or(Path::new("."));
    let name = p
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("invalid library path"))?;
    Ok(absolute(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })?
    .join(name))
}
pub struct Reader {
    pub(crate) index: Index,
    pub(crate) searcher: Searcher,
    pub(crate) fields: schema::Fields,
    pub(crate) payload: Payload,
    pub(crate) dir: PathBuf,
    pub(crate) source: Arc<Mutex<SourceState>>,
}
impl Reader {
    pub fn generation(&self) -> &str {
        &self.payload.build_id
    }
    pub fn sequence(&self) -> u64 {
        self.payload.catalogue.sequence
    }
    pub fn payload(&self) -> &Payload {
        &self.payload
    }
    pub fn generation_dir(&self) -> &Path {
        &self.dir
    }
    pub fn compatible(&self, snap: &Snapshot) -> bool {
        store::catalogue_compatible(&self.payload, snap)
    }
    /// Acquire once for each query. Do not retain the guard across requests.
    pub fn acquire<'a>(&'a self, snap: &Snapshot) -> Result<QueryReader<'a>> {
        self.acquire_at(snap, now())
    }
    pub(crate) fn acquire_at<'a>(&'a self, snap: &Snapshot, at: u64) -> Result<QueryReader<'a>> {
        if !self.compatible(snap) {
            bail!("library unavailable: incompatible catalogue");
        }
        let source = self.source.lock().unwrap_or_else(|e| e.into_inner());
        let head = source
            .head
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("library unavailable: unvalidated source"))?;
        if source.conflict || !store::source_compatible(&self.payload, head) {
            bail!("library unavailable: incompatible source");
        }
        let current = !source.failed
            && self.payload.catalogue.manifest_id == snap.id_hex()
            && self.payload.source.generation == head.generation
            && self.payload.source.sha256 == head.sha256;
        if at < self.payload.started
            || (!current
                && at.saturating_sub(self.payload.started) >= self.payload.settings.max_lag_secs)
        {
            bail!("library unavailable: lag expired");
        }
        Ok(QueryReader { inner: self })
    }
}
pub struct QueryReader<'a> {
    inner: &'a Reader,
}
impl QueryReader<'_> {
    pub fn searcher(&self) -> &Searcher {
        &self.inner.searcher
    }
    pub fn fields(&self) -> &schema::Fields {
        &self.inner.fields
    }
    pub fn index(&self) -> &Index {
        &self.inner.index
    }
    pub fn analyze(&self, q: &str) -> Vec<crate::ranked::schema::QueryTerm> {
        crate::ranked::schema::analyze(&self.inner.index, q)
    }
    pub fn hit(&self, addr: DocAddress) -> Result<Hit> {
        let d: TantivyDocument = self.inner.searcher.doc(addr)?;
        let f = &self.inner.fields;
        let identifier = d
            .get_first(f.id)
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing library id"))?
            .to_owned();
        let hash = d
            .get_first(f.btih)
            .and_then(|v| v.as_bytes())
            .ok_or_else(|| anyhow::anyhow!("missing library btih"))?;
        let btih = hash.try_into()?;
        let evidence = serde_json::from_str(
            d.get_first(f.evidence)
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing library evidence"))?,
        )?;
        Ok(Hit {
            identifier,
            btih,
            evidence,
        })
    }
    pub fn matched_fields(
        &self,
        addr: DocAddress,
        terms: &[crate::ranked::schema::QueryTerm],
    ) -> Result<Vec<(String, Vec<String>)>> {
        if terms.len() > 16 {
            bail!("library explanation term bound");
        }
        let f = self.fields();
        let mut out = Vec::new();
        for term in terms {
            let mut names = Vec::new();
            for (name, field, value) in [
                ("title", f.title, &term.title),
                ("title_plain", f.title_plain, &term.ident),
                ("identifier", f.ident, &term.ident),
                ("creator", f.creator, &term.ident),
                ("subject", f.subject, &term.title),
                ("description", f.description, &term.title),
            ] {
                let segment = self.searcher().segment_reader(addr.segment_ord);
                let inverted = segment.inverted_index(field)?;
                if let Some(mut postings) = inverted.read_postings(
                    &Term::from_field_text(field, value),
                    tantivy::schema::IndexRecordOption::Basic,
                )? {
                    use tantivy::DocSet;
                    if postings.doc() <= addr.doc_id && postings.seek(addr.doc_id) == addr.doc_id {
                        names.push(name.into());
                    }
                }
            }
            out.push((term.ident.clone(), names));
        }
        Ok(out)
    }
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub identifier: String,
    pub btih: [u8; 20],
    pub evidence: schema::Evidence,
}
impl Hit {
    pub fn binds(&self, r: &index_format::Record) -> bool {
        self.identifier == r.identifier && self.btih == r.infohash
    }
}
pub fn filter(
    f: &schema::Fields,
    media: Option<&str>,
    years: Option<(u16, u16)>,
    languages: &[String],
) -> Box<dyn Query> {
    let mut qs: Vec<(Occur, Box<dyn Query>)> = vec![(Occur::Must, Box::new(AllQuery))];
    if let Some(m) = media {
        qs.push((
            Occur::Must,
            Box::new(TermQuery::new(
                Term::from_field_text(f.mediatype, crate::ranked::schema::media_term(m)),
                tantivy::schema::IndexRecordOption::Basic,
            )),
        ));
    }
    if let Some((lo, hi)) = years {
        use std::ops::Bound::Included;
        qs.push((
            Occur::Must,
            Box::new(RangeQuery::new(
                Included(Term::from_field_u64(f.year, lo.into())),
                Included(Term::from_field_u64(f.year, hi.into())),
            )),
        ));
    }
    if !languages.is_empty() {
        let q = BooleanQuery::new(
            languages
                .iter()
                .map(|l| {
                    (
                        Occur::Should,
                        Box::new(TermQuery::new(
                            Term::from_field_text(f.language, l),
                            tantivy::schema::IndexRecordOption::Basic,
                        )) as Box<dyn Query>,
                    )
                })
                .collect(),
        );
        qs.push((Occur::Must, Box::new(q)));
    }
    Box::new(ConstScoreQuery::new(Box::new(BooleanQuery::new(qs)), 0.0))
}
pub fn count(q: &QueryReader<'_>, query: &dyn Query) -> tantivy::Result<usize> {
    q.searcher().search(query, &Count)
}
