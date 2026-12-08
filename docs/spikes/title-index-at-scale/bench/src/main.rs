use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::hint::black_box;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use tantivy::collector::{Count, FacetCollector, TopDocs};
use tantivy::merge_policy::NoMergePolicy;
use tantivy::query::{Query, QueryParser, TermQuery};
use tantivy::schema::{
    Facet, Field, INDEXED, IndexRecordOption, STORED, STRING, Schema, TEXT, TextFieldIndexing,
    TextOptions, Value,
};
use tantivy::tokenizer::RegexTokenizer;
use tantivy::{Index, IndexWriter, ReloadPolicy, Searcher, TantivyDocument, Term};

const WRITER_THREADS: usize = 4;
const WRITER_HEAP: usize = 320_000_000;
const TOP: usize = 25;
const OLD_WORD: &str = "zzspikestale";
const NEW_WORD: &str = "zzspikefresh";
const STRESS_WORD: &str = "zzspikecommon";
const MIX: &[&str] = &[
    "popeye",
    "jazz",
    "minecraft",
    "new york",
    "radio drama",
    "civil war",
    "world war two",
    "alice in wonderland",
    "star trek voyager",
    "linux",
    "public domain",
    "music",
];

#[derive(Clone, Deserialize, Serialize)]
struct Row {
    identifier: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    mediatype: Option<String>,
    #[serde(default)]
    collection: Option<Vec<String>>,
    #[serde(default)]
    item_size: Option<u64>,
}

#[derive(Deserialize)]
struct CorpusPart {
    file: PathBuf,
    seq: u64,
    count: usize,
}

#[derive(Clone, Copy)]
struct Fields {
    title: Field,
    identifier: Field,
    raw: Field,
    media: Field,
    collections: Field,
    size: Field,
    segment: Field,
}

fn new_index(path: &Path) -> Result<Index> {
    let mut builder = Schema::builder();
    builder.add_text_field(
        "title",
        TextOptions::default().set_indexing_options(
            TEXT.get_indexing_options()
                .unwrap()
                .clone()
                .set_tokenizer("en_stem"),
        ),
    );
    builder.add_text_field(
        "identifier",
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer("identifier")
                .set_index_option(IndexRecordOption::Basic),
        ),
    );
    builder.add_text_field("identifier_raw", STRING | STORED);
    builder.add_facet_field("mediatype", INDEXED);
    builder.add_facet_field("collections", INDEXED);
    builder.add_u64_field("size", tantivy::schema::FAST);
    builder.add_u64_field("catalogue_segment", tantivy::schema::FAST);
    let index = Index::create_in_dir(path, builder.build())?;
    register_tokenizers(&index)?;
    Ok(index)
}

fn register_tokenizers(index: &Index) -> Result<()> {
    index
        .tokenizers()
        .register("identifier", RegexTokenizer::new("[^_.-]+")?);
    Ok(())
}

fn fields(index: &Index) -> Result<Fields> {
    let schema = index.schema();
    Ok(Fields {
        title: schema.get_field("title")?,
        identifier: schema.get_field("identifier")?,
        raw: schema.get_field("identifier_raw")?,
        media: schema.get_field("mediatype")?,
        collections: schema.get_field("collections")?,
        size: schema.get_field("size")?,
        segment: schema.get_field("catalogue_segment")?,
    })
}

fn document(row: &Row, fields: Fields, sequence: u64) -> TantivyDocument {
    let mut doc = TantivyDocument::default();
    doc.add_text(fields.raw, &row.identifier);
    doc.add_text(fields.identifier, &row.identifier);
    doc.add_text(fields.title, row.title.as_deref().unwrap_or(""));
    let media = row
        .mediatype
        .as_deref()
        .filter(|kind| !kind.is_empty())
        .unwrap_or("unknown");
    doc.add_facet(fields.media, Facet::from_path([media]));
    for collection in row.collection.iter().flatten() {
        doc.add_facet(fields.collections, Facet::from_path([collection]));
    }
    doc.add_u64(fields.size, row.item_size.unwrap_or(0));
    doc.add_u64(fields.segment, sequence);
    doc
}

fn rss() -> Result<BTreeMap<String, u64>> {
    Ok(fs::read_to_string("/proc/self/status")?
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            if !matches!(name, "VmRSS" | "VmHWM" | "RssAnon" | "RssFile" | "RssShmem") {
                return None;
            }
            Some((
                name.to_owned(),
                value.split_whitespace().next()?.parse().ok()?,
            ))
        })
        .collect())
}

fn bytes_in(path: &Path) -> Result<u64> {
    let mut result = 0;
    for file in fs::read_dir(path)? {
        result += file?.metadata()?.len();
    }
    Ok(result)
}

fn manual_reader(index: &Index) -> Result<tantivy::IndexReader> {
    Ok(index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()?)
}

fn writer(index: &Index) -> Result<IndexWriter> {
    let writer = index.writer_with_num_threads(WRITER_THREADS, WRITER_HEAP)?;
    writer.set_merge_policy(Box::new(NoMergePolicy));
    Ok(writer)
}

fn build(corpus: &Path, output: &Path, target: usize, segmented: bool, mode: &str) -> Result<()> {
    let start = Instant::now();
    let parts: Vec<CorpusPart> = serde_json::from_reader(File::open(corpus)?)?;
    let unique: usize = parts.iter().map(|part| part.count).sum();
    let copies = if mode == "repeat" {
        target.div_ceil(unique)
    } else {
        1
    };
    let total = unique * copies;
    ensure!(
        !segmented || copies == 1,
        "logical segments require unique input"
    );
    ensure!(
        matches!(mode, "" | "stress" | "repeat"),
        "unknown build mode"
    );
    ensure!(
        target <= total,
        "{target} exceeds available corpus size {total}"
    );
    fs::create_dir(output)?;
    let index = new_index(output)?;
    let fields = fields(&index)?;
    let mut writer = writer(&index)?;
    let mut fixture = (segmented || copies > 1)
        .then(|| File::create(output.with_extension("refresh.jsonl")).map(BufWriter::new))
        .transpose()?;
    let mut ordinal = 0;
    let mut physical_before = 0;
    let mut input_seen = 0;
    for (copy, part) in (0..copies).flat_map(|copy| parts.iter().map(move |part| (copy, part))) {
        let quota = (input_seen + part.count) * target / total - input_seen * target / total;
        input_seen += part.count;
        let source = BufReader::new(File::open(corpus.parent().unwrap().join(&part.file))?);
        let mut consumed = 0;
        for (i, line) in source.lines().enumerate() {
            let line = line?;
            if (i + 1) * quota / part.count == i * quota / part.count {
                continue;
            }
            let mut row: Row = serde_json::from_str(&line)?;
            if copies > 1 {
                row.identifier = format!("rep{copy:02}-{}", row.identifier);
                if ordinal % 16 == 0 {
                    let title = row.title.get_or_insert_with(String::new);
                    title.push_str(&format!(" zzspikeedition{copy:02}"));
                }
            }
            if let Some(fixture) = &mut fixture
                && ordinal % (target / 20_000).max(1) == 0
            {
                serde_json::to_writer(&mut *fixture, &row)?;
                fixture.write_all(b"\n")?;
                let title = row.title.get_or_insert_with(String::new);
                title.push(' ');
                title.push_str(OLD_WORD);
            }
            if mode == "stress" && ordinal % 4 == 0 {
                let title = row.title.get_or_insert_with(String::new);
                title.push(' ');
                title.push_str(STRESS_WORD);
            }
            writer.add_document(document(&row, fields, part.seq))?;
            ordinal += 1;
            consumed += 1;
        }
        ensure!(
            consumed == quota,
            "wrong row count for {}",
            part.file.display()
        );
        if segmented {
            writer.commit()?;
            physical_before = index.searchable_segment_ids()?.len();
        }
        eprintln!(
            "seq={} indexed={consumed} cumulative={ordinal} physical={physical_before}",
            part.seq
        );
    }
    if let Some(fixture) = &mut fixture {
        fixture.flush()?;
    }
    if !segmented {
        writer.commit()?;
    }
    writer.wait_merging_threads()?;
    let elapsed = start.elapsed();
    let reader = manual_reader(&index)?;
    let searcher = reader.searcher();
    ensure!(searcher.num_docs() == target as u64);
    println!(
        "{}",
        json!({
            "phase": "build", "docs": target, "elapsed_s": elapsed.as_secs_f64(),
            "bytes": bytes_in(output)?, "memory_kib": rss()?, "writer_threads": WRITER_THREADS,
            "writer_heap_bytes": WRITER_HEAP, "physical_segments": searcher.segment_readers().len(),
            "segmented": segmented, "mode": mode, "virtual_copies": copies
        })
    );
    Ok(())
}

struct Answer {
    facets: BTreeMap<String, u64>,
    ids: Vec<String>,
    total: u64,
}

fn answer(searcher: &Searcher, query: &dyn Query, fields: Fields) -> Result<Answer> {
    // Separate passes preserve TopDocs' score pruning and let the exhaustive
    // facet traversal skip score computation. Every document has one root child.
    let top = searcher.search(query, &TopDocs::with_limit(TOP).order_by_score())?;
    let mut facets = FacetCollector::for_field("mediatype");
    facets.add_facet(Facet::root());
    let counts = searcher.search(query, &facets)?;
    let facets: BTreeMap<_, _> = counts
        .get(Facet::root())
        .map(|(facet, count)| (facet.to_string(), count))
        .collect();
    let mut ids = Vec::with_capacity(top.len());
    for (_, address) in top {
        let original: TantivyDocument = searcher.doc(address)?;
        ids.push(
            original
                .get_first(fields.raw)
                .and_then(|value| value.as_str())
                .context("stored id")?
                .to_owned(),
        );
    }
    let total = facets.values().sum();
    Ok(Answer { facets, ids, total })
}

fn percentile(sorted_ms: &[f64], pct: usize) -> f64 {
    sorted_ms[(sorted_ms.len() * pct).div_ceil(100) - 1]
}

fn probe(path: &Path, name: &str, threads: usize) -> Result<()> {
    let start = Instant::now();
    let mut index = Index::open_in_dir(path)?;
    register_tokenizers(&index)?;
    if threads > 1 {
        index.set_multithread_executor(threads)?;
    }
    let reader = manual_reader(&index)?;
    let searcher = reader.searcher();
    let opened_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let timer = Instant::now();
    let fields = fields(&index)?;
    let query = QueryParser::for_index(&index, vec![fields.title]).parse_query(name)?;
    let result = answer(&searcher, query.as_ref(), fields)?;
    let query_ms = timer.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "{}",
        json!({
            "phase": "first-query", "docs": searcher.num_docs(), "query": name,
            "search_threads": threads, "open_ms": opened_ms, "query_ms": query_ms,
            "matches": result.total, "memory_kib": rss()?
        })
    );
    Ok(())
}

fn serve(path: &Path, common: &str, threads: usize, repeats: usize) -> Result<()> {
    let start = Instant::now();
    let mut index = Index::open_in_dir(path)?;
    register_tokenizers(&index)?;
    if threads > 1 {
        index.set_multithread_executor(threads)?;
    }
    let reader = manual_reader(&index)?;
    let searcher = reader.searcher();
    let opened_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let open_rss = rss()?;
    let fields = fields(&index)?;
    let mut parser = QueryParser::for_index(&index, vec![fields.title]);
    parser.set_conjunction_by_default();

    let names = MIX.iter().copied().chain([common]).collect::<Vec<_>>();
    let mut counts = Vec::new();
    let mut first_ms = Vec::new();
    let mut timings = vec![Vec::with_capacity(repeats); names.len()];
    for name in &names {
        let timer = Instant::now();
        let query = parser.parse_query(name)?;
        let result = answer(&searcher, query.as_ref(), fields)?;
        first_ms.push(timer.elapsed().as_secs_f64() * 1_000.0);
        ensure!(result.ids.len() as u64 == result.total.min(TOP as u64));
        ensure!(result.total == searcher.search(query.as_ref(), &Count)? as u64);
        counts.push((result.total, result.facets));
    }
    let mut pool = Vec::with_capacity(MIX.len() * repeats);
    for round in 0..repeats {
        // Rotate the starting query each round. Every query runs once per round.
        for step in 0..names.len() {
            let i = (step + round * 5) % names.len();
            let timer = Instant::now();
            let query = parser.parse_query(names[i])?;
            black_box(answer(&searcher, query.as_ref(), fields)?);
            let elapsed = timer.elapsed().as_secs_f64() * 1_000.0;
            timings[i].push(elapsed);
            if i < MIX.len() {
                pool.push(elapsed);
            }
        }
    }
    pool.sort_by(f64::total_cmp);
    let per_query: Vec<_> = timings
        .iter_mut()
        .enumerate()
        .map(|(i, samples)| {
            samples.sort_by(f64::total_cmp);
            json!({"query": names[i], "total": counts[i].0, "facets": counts[i].1,
               "first_ms": first_ms[i], "p50_ms": percentile(samples, 50),
               "p99_ms": percentile(samples, 99)})
        })
        .collect();
    println!(
        "{}",
        json!({
            "phase": "serve", "docs": searcher.num_docs(), "open_ms": opened_ms,
            "bytes": bytes_in(path)?, "open_memory_kib": open_rss, "warm_memory_kib": rss()?,
            "search_threads": threads, "physical_segments": searcher.segment_readers().len(),
            "mix_samples": pool.len(), "common_samples": repeats, "common": common,
            "mix_p50_ms": percentile(&pool, 50), "mix_p99_ms": percentile(&pool, 99),
            "queries": per_query
        })
    );
    Ok(())
}

fn check_counts(
    searcher: &Searcher,
    query: &dyn Query,
    fields: Fields,
    expected: u64,
) -> Result<()> {
    let result = answer(searcher, query, fields)?;
    ensure!(
        result.total == expected,
        "expected {expected} matches, got {}",
        result.total
    );
    ensure!(result.ids.len() as u64 == expected.min(TOP as u64));
    ensure!(result.ids.iter().collect::<HashSet<_>>().len() == result.ids.len());
    Ok(())
}

fn term_query(field: Field, value: &str) -> TermQuery {
    TermQuery::new(
        Term::from_field_text(field, value),
        IndexRecordOption::Basic,
    )
}

fn refresh(path: &Path, fixture: &Path, unmasked: &Path, sequence: u64) -> Result<()> {
    let index = Index::open_in_dir(path)?;
    register_tokenizers(&index)?;
    let fields = fields(&index)?;
    let fixture: Vec<Row> = BufReader::new(File::open(fixture)?)
        .lines()
        .map(|line| Ok(serde_json::from_str(&line?)?))
        .collect::<Result<_>>()?;
    ensure!(fixture.len() == 20_000);
    let reader = manual_reader(&index)?;
    let old = reader.searcher();
    let old_bytes = bytes_in(path)?;
    let parser = QueryParser::for_index(&index, vec![fields.title]);
    let old_marker = parser.parse_query(OLD_WORD)?;
    let new_marker = parser.parse_query(NEW_WORD)?;
    check_counts(&old, old_marker.as_ref(), fields, 20_000)?;
    check_counts(&old, new_marker.as_ref(), fields, 0)?;

    let start = Instant::now();
    let mut writer = writer(&index)?;
    for row in &fixture {
        writer.delete_term(Term::from_field_text(fields.raw, &row.identifier));
    }
    for original in fixture.iter().step_by(2) {
        let mut row = original.clone();
        let title = row.title.get_or_insert_with(String::new);
        title.push(' ');
        title.push_str(NEW_WORD);
        row.mediatype = Some("software".into());
        writer.add_document(document(&row, fields, sequence))?;
    }
    for (i, original) in fixture.iter().cycle().take(40_000).enumerate() {
        let mut row = original.clone();
        row.identifier = format!("zz-spike-refresh-{i:05}-{}", original.identifier);
        writer.add_document(document(&row, fields, sequence))?;
    }
    let staged_s = start.elapsed().as_secs_f64();
    writer.commit()?;
    writer.wait_merging_threads()?;
    let committed_s = start.elapsed().as_secs_f64();
    reader.reload()?;
    let adopted_s = start.elapsed().as_secs_f64();
    let adopted_bytes = bytes_in(path)?;
    let current = reader.searcher();

    // Validate the old pinned reader, visibility and per-facet counts through
    // the same collectors used in the benchmark, plus exact-id spot checks.
    check_counts(&old, old_marker.as_ref(), fields, 20_000)?;
    check_counts(&current, old_marker.as_ref(), fields, 0)?;
    check_counts(&current, new_marker.as_ref(), fields, 10_000)?;
    let replacements = answer(&current, new_marker.as_ref(), fields)?;
    ensure!(replacements.facets == BTreeMap::from([("/software".to_string(), 10_000)]));
    for (i, row) in fixture.iter().enumerate().step_by(101) {
        check_counts(
            &current,
            &term_query(fields.raw, &row.identifier),
            fields,
            u64::from(i % 2 == 0),
        )?;
    }
    ensure!(current.num_docs() == old.num_docs() + 30_000);

    // Counterfactual control: identical final postings and metadata except for
    // delete references. Hard links avoid rewriting either index's postings.
    fs::create_dir(unmasked)?;
    let mut meta: JsonValue = serde_json::from_reader(File::open(path.join("meta.json"))?)?;
    let mut touched = 0;
    for segment in meta["segments"]
        .as_array_mut()
        .context("segments in meta.json")?
    {
        if let Some(deletes) = segment
            .as_object_mut()
            .context("segment object")?
            .get_mut("deletes")
        {
            touched += usize::from(!deletes.is_null());
            *deletes = JsonValue::Null;
        }
    }
    ensure!(touched > 0, "expected delete metadata");
    for file in fs::read_dir(path)? {
        let file = file?;
        let name = file.file_name();
        if name != "meta.json" {
            fs::hard_link(file.path(), unmasked.join(name))?;
        }
    }
    serde_json::to_writer(File::create(unmasked.join("meta.json"))?, &meta)?;
    let control = Index::open_in_dir(unmasked)?;
    let unmasked = manual_reader(&control)?.searcher();
    check_counts(&unmasked, old_marker.as_ref(), fields, 20_000)?;
    ensure!(unmasked.num_docs() == current.num_docs() + 20_000);
    println!(
        "{}",
        json!({
            "phase": "refresh", "new_docs": current.num_docs(), "old_docs": old.num_docs(),
            "masked_docs": 20_000, "replacements": 10_000, "adds": 40_000, "tombstones": 10_000,
            "staged_s": staged_s, "commit_total_s": committed_s, "adopt_total_s": adopted_s,
            "memory_kib_including_fixture_and_two_open_readers": rss()?, "added_bytes": adopted_bytes - old_bytes,
            "old_physical_segments": old.segment_readers().len(), "masked_physical_segments": touched,
            "current_physical_segments": current.segment_readers().len(),
            "verified": true
        })
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("build") if args.len() >= 5 && args.len() <= 6 => build(
            Path::new(&args[1]),
            Path::new(&args[2]),
            args[3].parse()?,
            args[4].parse()?,
            args.get(5).map_or("", String::as_str),
        ),
        Some("serve") if args.len() == 5 => serve(
            Path::new(&args[1]),
            &args[2],
            args[3].parse()?,
            args[4].parse()?,
        ),
        Some("probe") if args.len() == 4 => probe(Path::new(&args[1]), &args[2], args[3].parse()?),
        Some("refresh") if args.len() == 5 => refresh(
            Path::new(&args[1]),
            Path::new(&args[2]),
            Path::new(&args[3]),
            args[4].parse()?,
        ),
        _ => anyhow::bail!(
            "build CORPUS-MANIFEST INDEX DOCS SEGMENTED [stress|repeat] | serve INDEX COMMON THREADS REPEATS | probe INDEX WORD THREADS | refresh INDEX FIXTURE UNMASKED SEQUENCE"
        ),
    }
}
