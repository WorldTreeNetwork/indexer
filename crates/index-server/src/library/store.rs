use super::*;
use crate::ranked::store::{Payload as Catalogue, Relation};
use anyhow::Context;
use library_format::NORMALIZATION_VERSION;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
};
use tantivy::indexer::IndexWriterOptions;
use tantivy::{merge_policy::NoMergePolicy, IndexWriter, ReloadPolicy, TantivyDocument};
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    pub documents: u64,
    pub bound: u64,
    pub absent: u64,
    pub mismatch: u64,
    pub orphans: u64,
    pub clipped: u64,
    pub year_known: u64,
    pub language_known: u64,
    pub language_present: u64,
    pub language_unmapped: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Payload {
    pub format: String,
    pub verified: bool,
    pub build_id: String,
    pub started: u64,
    pub settings: Settings,
    pub catalogue: Catalogue,
    pub source: library_format::Head,
    pub normalization: u32,
    pub counts: Counts,
    pub probes: Vec<(String, [u8; 20])>,
    #[serde(default)]
    pub language_diagnostics: LanguageDiagnostics,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LanguageDiagnostics {
    pub values: Vec<(String, u64)>,
    pub untracked: u64,
    pub clipped: u64,
}
#[derive(Default)]
struct Unmapped {
    values: BTreeMap<String, u64>,
    untracked: u64,
    clipped: u64,
}
impl Unmapped {
    fn observe(&mut self, row: &library_format::Row) {
        for raw in &row.language.values {
            if library_format::language::code(raw).is_some() {
                continue;
            }
            let (key, cut) = library_format::clip(raw, 64);
            self.clipped += u64::from(cut);
            if let Some(n) = self.values.get_mut(key) {
                *n += 1;
            } else if self.values.len() < 4096 {
                self.values.insert(key.into(), 1);
            } else {
                self.untracked += 1;
            }
        }
    }
    fn finish(self) -> LanguageDiagnostics {
        let mut values: Vec<_> = self.values.into_iter().collect();
        values.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        values.truncate(32);
        LanguageDiagnostics {
            values,
            untracked: self.untracked,
            clipped: self.clipped,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Started,
    Batch,
    Unverified,
    Verified,
    BeforePublish,
}
pub(crate) fn catalogue_compatible(p: &Payload, snap: &Snapshot) -> bool {
    matches!(
        crate::ranked::store::relate(&p.catalogue, snap.manifest(), snap.id()),
        Relation::Paired | Relation::Ancestor(_)
    )
}
pub(crate) fn source_compatible(p: &Payload, h: &library_format::Head) -> bool {
    p.normalization == NORMALIZATION_VERSION
        && p.source.version == h.version
        && p.source.query == h.query
        && p.source.projection == h.projection
        && p.source.lineage == h.lineage
        && p.source.generation <= h.generation
        && (p.source.generation != h.generation
            || (p.source.sha256 == h.sha256 && p.source.sweep == h.sweep))
}
pub(crate) fn sync(dir: &Path) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_file() {
            File::open(&p)?.sync_all()?;
        }
    }
    File::open(dir)?.sync_all()?;
    Ok(())
}
/// Sum of file lengths. The index writer deletes merged segment files while this walks, so a file
/// that vanishes between listing and stat counts as zero instead of failing the build.
fn bytes(dir: &Path) -> Result<u64> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let mut total = 0;
    for e in fs::read_dir(dir)? {
        let e = match e {
            Ok(e) => e,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e.into()),
        };
        let m = match e.metadata() {
            Ok(m) => m,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e.into()),
        };
        total += if m.is_dir() {
            match bytes(&e.path()) {
                Ok(n) => n,
                Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(gone) => 0,
                Err(e) => return Err(e),
            }
        } else {
            m.len()
        };
    }
    Ok(total)
}
fn bound(dir: &Path, max: u64) -> Result<()> {
    if bytes(dir)? > max {
        bail!("library generation exceeds byte refusal threshold");
    }
    Ok(())
}
fn writer(index: &Index, s: &Settings) -> Result<IndexWriter> {
    Ok(index.writer_with_options(
        IndexWriterOptions::builder()
            .num_worker_threads(s.index_threads)
            .num_merge_threads(crate::ranked::merge_threads_for(
                s.index_threads,
                crate::ranked::machine_cores(),
            ))
            .memory_budget_per_thread(s.heap_bytes / s.index_threads)
            .build(),
    )?)
}
fn commit(w: &mut IndexWriter, p: &Payload) -> Result<()> {
    let mut prepared = w.prepare_commit()?;
    prepared.set_payload(&serde_json::to_string(p)?);
    prepared.commit()?;
    Ok(())
}
/// Files owned by committed segments, excluding meta.json and mutable bookkeeping.
pub fn segment_files(index: &Index, dir: &Path) -> Result<BTreeMap<String, String>> {
    use sha1::{Digest, Sha1};
    let mut out = BTreeMap::new();
    let _ = index;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !path.is_file() || name.starts_with('.') || name == "meta.json" {
            continue;
        }
        let mut h = Sha1::new();
        let mut file = File::open(path)?;
        let mut buf = [0u8; 65536];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        out.insert(name, format!("{:x}", h.finalize()));
    }
    Ok(out)
}
fn verify(index: &Index, p: &Payload) -> Result<Searcher> {
    if index.schema() != schema::schema() {
        bail!("library schema mismatch");
    }
    if !index.validate_checksum()?.is_empty() {
        bail!("library checksum mismatch");
    }
    let reader: tantivy::IndexReader = index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()?;
    let searcher = reader.searcher();
    if searcher.num_docs() != p.counts.documents {
        bail!("library document count mismatch");
    }
    let f = schema::fields(index)?;
    for (id, hash) in &p.probes {
        let q = TermQuery::new(
            Term::from_field_text(f.id, id),
            tantivy::schema::IndexRecordOption::Basic,
        );
        let found = searcher.search(
            &q,
            &tantivy::collector::TopDocs::with_limit(2).order_by_score(),
        )?;
        if found.len() != 1 {
            bail!("library probe missing/duplicate");
        }
        let d: TantivyDocument = searcher.doc(found[0].1)?;
        if d.get_first(f.btih).and_then(|v| v.as_bytes()) != Some(hash.as_slice()) {
            bail!("library probe binding mismatch");
        }
    }
    Ok(searcher)
}
fn configured_settings(rt: &Runtime, head: &library_format::Head) -> Settings {
    let mut settings = rt.cfg.settings.clone();
    settings.description &= head.projection == "prose";
    settings
}
pub(crate) fn open(rt: &Runtime, dir: &Path) -> Result<Arc<Reader>> {
    let mut index = Index::open_in_dir(dir)?;
    crate::ranked::schema::register(&index)?;
    index.set_multithread_executor(rt.cfg.settings.search_threads)?;
    let p: Payload = serde_json::from_str(
        index
            .load_metas()?
            .payload
            .as_deref()
            .context("missing library payload")?,
    )?;
    if !p.verified
        || p.format != schema::FORMAT
        || p.settings != configured_settings(rt, &p.source)
        || p.normalization != NORMALIZATION_VERSION
    {
        bail!("incomplete or incompatible library generation");
    }
    bound(dir, rt.cfg.settings.max_bytes)?;
    let searcher = verify(&index, &p)?;
    let fields = schema::fields(&index)?;
    Ok(Arc::new(Reader {
        index,
        searcher,
        fields,
        payload: p,
        dir: dir.into(),
        source: rt.source.clone(),
    }))
}
fn stamp_verified(index: &Index, dir: &Path, settings: &Settings, p: &mut Payload) -> Result<()> {
    let before = segment_files(index, dir)?;
    let mut ids = index.searchable_segment_ids()?;
    ids.sort();
    let mut stamp = writer(index, settings)?;
    stamp.set_merge_policy(Box::new(NoMergePolicy));
    p.verified = true;
    commit(&mut stamp, p)?;
    stamp.wait_merging_threads()?;
    let stamped = Index::open_in_dir(dir)?;
    let mut after_ids = stamped.searchable_segment_ids()?;
    after_ids.sort();
    if after_ids != ids || segment_files(&stamped, dir)? != before {
        bail!("verification stamp changed segment identities or data files");
    }
    Ok(())
}
/// Build from inputs already pinned after `started` was captured. Does not publish.
pub(crate) fn build(
    rt: &Runtime,
    snap: &Snapshot,
    mut source: library_format::Reader,
    started: u64,
    mut hook: impl FnMut(Stage) -> Result<()>,
) -> Result<Arc<Reader>> {
    rt.cfg.validate()?;
    let mut random = [0u8; 16];
    getrandom::getrandom(&mut random).map_err(|e| anyhow::anyhow!("build identity: {e}"))?;
    let build_id = crate::state::hex(&random);
    fs::create_dir_all(&rt.root)?;
    if let Some(parent) = rt.root.parent() {
        File::open(parent)?.sync_all()?;
    }
    let dir = rt.root.join(format!("g-{build_id}"));
    fs::create_dir(&dir)?;
    File::open(&rt.root)?.sync_all()?;
    let result = (|| -> Result<Arc<Reader>> {
        let settings = configured_settings(rt, &source.head);
        let mut index = Index::create_in_dir(&dir, schema::schema())?;
        crate::ranked::schema::register(&index)?;
        index.set_multithread_executor(settings.search_threads)?;
        let f = schema::fields(&index)?;
        let mut w = writer(&index, &settings)?;
        hook(Stage::Started)?;
        let mut walk = crate::ranked::entries::Merged::new(snap)?;
        let mut row = source.next_row()?;
        let mut counts = Counts::default();
        let mut unmapped = Unmapped::default();
        let mut probes = Vec::new();
        let mut last_probe = None;
        while let Some((record, _)) = walk.next_record()? {
            while row
                .as_ref()
                .is_some_and(|r| r.identifier < record.identifier)
            {
                counts.orphans += 1;
                row = source.next_row()?;
            }
            let matching = row.as_ref().filter(|r| r.identifier == record.identifier);
            let (doc, e) = schema::document(&index, &f, &record, matching, settings.description)?;
            counts.documents += 1;
            match e.state.as_str() {
                "bound" => counts.bound += 1,
                "mismatch" => counts.mismatch += 1,
                _ => counts.absent += 1,
            };
            counts.clipped += u64::from(e.index_clipped);
            counts.year_known += u64::from(e.year.is_some());
            counts.language_known += u64::from(!e.languages.is_empty());
            if let Some(row) =
                matching.filter(|row| row.binds(&record.identifier, &record.infohash))
            {
                counts.language_present += u64::from(row.language.present);
                counts.language_unmapped +=
                    u64::from(row.language.present && e.languages.is_empty());
                unmapped.observe(row);
            }
            if probes.len() < 63 {
                probes.push((record.identifier.clone(), record.infohash));
            }
            last_probe = Some((record.identifier, record.infohash));
            w.add_document(doc)?;
            if counts.documents.is_multiple_of(256) {
                hook(Stage::Batch)?;
                bound(&dir, settings.max_bytes)?;
            }
            if matching.is_some() {
                row = source.next_row()?;
            }
        }
        while row.is_some() {
            counts.orphans += 1;
            row = source.next_row()?;
        }
        if let Some(last) = last_probe {
            if !probes.contains(&last) {
                probes.push(last);
            }
        }
        let mut p = Payload {
            format: schema::FORMAT.into(),
            verified: false,
            build_id,
            started,
            settings: settings.clone(),
            catalogue: Catalogue::of(snap.manifest(), snap.id()),
            source: source.head,
            normalization: NORMALIZATION_VERSION,
            counts,
            probes,
            language_diagnostics: unmapped.finish(),
        };
        tracing::info!(
            language_present = p.counts.language_present,
            language_unmapped = p.counts.language_unmapped,
            untracked = p.language_diagnostics.untracked,
            clipped = p.language_diagnostics.clipped,
            "library normalization counts"
        );
        commit(&mut w, &p)?;
        w.wait_merging_threads()?;
        sync(&dir)?;
        bound(&dir, settings.max_bytes)?;
        hook(Stage::Unverified)?;
        let check = Index::open_in_dir(&dir)?;
        crate::ranked::schema::register(&check)?;
        verify(&check, &p)?;
        stamp_verified(&index, &dir, &settings, &mut p)?;
        sync(&dir)?;
        bound(&dir, settings.max_bytes)?;
        File::open(&rt.root)?.sync_all()?;
        hook(Stage::Verified)?;
        open(rt, &dir)
    })();
    if result.is_err() {
        // Never remove a completed verified generation after a simulated post-stamp crash.
        let complete = Index::open_in_dir(&dir)
            .ok()
            .and_then(|i| i.load_metas().ok())
            .and_then(|m| m.payload)
            .and_then(|v| serde_json::from_str::<Payload>(&v).ok())
            .is_some_and(|p| p.verified);
        if !complete {
            let _ = fs::remove_dir_all(&dir);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn payload_only_stamp_preserves_multiple_segment_files() {
        let d = tempfile::tempdir().unwrap();
        let index = Index::create_in_dir(d.path(), schema::schema()).unwrap();
        crate::ranked::schema::register(&index).unwrap();
        let f = schema::fields(&index).unwrap();
        let settings = Settings {
            max_bytes: 100_000_000,
            max_lag_secs: 600,
            ..Default::default()
        };
        let m = index_format::Manifest::genesis([1; 32], 16384, 1);
        let source = library_format::Head {
            version: 1,
            lineage: "a".into(),
            sweep: "b".into(),
            generation: 1,
            query: "*:*".into(),
            projection: "short".into(),
            file: "b.jsonl".into(),
            rows: 0,
            bytes: 0,
            sha256: String::new(),
            counters: Default::default(),
        };
        let mut p = Payload {
            format: schema::FORMAT.into(),
            verified: false,
            build_id: "build".into(),
            started: 1,
            settings: settings.clone(),
            catalogue: Catalogue::of(&m, &[0; 32]),
            source,
            normalization: NORMALIZATION_VERSION,
            counts: Counts::default(),
            probes: vec![],
            language_diagnostics: Default::default(),
        };
        let mut w = writer(&index, &settings).unwrap();
        w.set_merge_policy(Box::new(NoMergePolicy));
        for record in crate::testing::synthetic_records(3) {
            let (doc, _) = schema::document(&index, &f, &record, None, false).unwrap();
            w.add_document(doc).unwrap();
            p.counts.documents += 1;
            commit(&mut w, &p).unwrap();
        }
        w.wait_merging_threads().unwrap();
        assert_eq!(index.searchable_segment_ids().unwrap().len(), 3);
        verify(&index, &p).unwrap();
        let before = segment_files(&index, d.path()).unwrap();
        let mut ids = index.searchable_segment_ids().unwrap();
        ids.sort();
        stamp_verified(&index, d.path(), &settings, &mut p).unwrap();
        let after = Index::open_in_dir(d.path()).unwrap();
        let mut after_ids = after.searchable_segment_ids().unwrap();
        after_ids.sort();
        assert_eq!(after_ids, ids);
        assert_eq!(segment_files(&after, d.path()).unwrap(), before);
        assert!(
            serde_json::from_str::<Payload>(
                after.load_metas().unwrap().payload.as_deref().unwrap()
            )
            .unwrap()
            .verified
        );
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    #[test]
    fn unmapped_retention_is_bounded_and_clipped() {
        let mut tracker = Unmapped::default();
        for i in 0..5000 {
            let row = library_format::Row {
                identifier: "a".into(),
                btih: [1; 20],
                source_updated: Default::default(),
                creator: Default::default(),
                subject: Default::default(),
                date: Default::default(),
                description: Default::default(),
                language: library_format::Field::source(
                    Some(&serde_json::json!([
                        "English",
                        format!("unknown-{i:05}-{}", "é".repeat(100))
                    ])),
                    true,
                ),
            };
            tracker.observe(&row);
        }
        assert_eq!(tracker.values.len(), 4096);
        let got = tracker.finish();
        assert_eq!(got.values.len(), 32);
        assert_eq!(got.untracked, 904);
        assert_eq!(got.clipped, 5000);
        assert!(got.values.iter().all(|(v, _)| v.len() <= 64));
    }
}
