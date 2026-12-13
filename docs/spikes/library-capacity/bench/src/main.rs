use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Instant};
use tantivy::{
    Index, TantivyDocument, Term,
    collector::{Count, TopDocs},
    query::{BooleanQuery, Occur, Query, QueryParser, TermQuery},
    schema::{IndexRecordOption, STORED, STRING, Schema, TEXT},
};
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}
fn bytes(p: &Path) -> u64 {
    fs::read_dir(p)
        .unwrap()
        .map(|x| {
            let p = x.unwrap().path();
            if p.is_dir() {
                bytes(&p)
            } else {
                fs::metadata(p).unwrap().len()
            }
        })
        .sum()
}
fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p) as usize]
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let source = fs::read_to_string(&args[1])?;
    let rows: Vec<Value> = source
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let n: usize = args[3].parse()?;
    for mode in ["title", "short", "prose"] {
        let path = Path::new(&args[2]).join(mode);
        fs::create_dir_all(&path)?;
        let mut s = Schema::builder();
        let title = s.add_text_field("title", TEXT);
        let short = s.add_text_field("short", TEXT);
        let prose = s.add_text_field("prose", TEXT);
        let lang = s.add_text_field("language", STRING);
        let year = s.add_text_field("year", STRING);
        let id = s.add_text_field("id", STRING | STORED);
        let index = Index::create_in_dir(&path, s.build())?;
        let mut w = index.writer_with_num_threads::<TantivyDocument>(1, 50_000_000)?;
        let start = Instant::now();
        for i in 0..n {
            let r = &rows[i % rows.len()];
            let mut d = TantivyDocument::default();
            d.add_text(id, format!("{:08}", i));
            d.add_text(title, text(&r["title"]));
            if mode != "title" {
                d.add_text(
                    short,
                    format!("{} {}", text(&r["creator"]), text(&r["subject"])),
                );
            }
            if mode == "prose" {
                d.add_text(prose, text(&r["description"]));
            }
            d.add_text(lang, text(&r["language"]));
            let date = text(&r["date"]);
            d.add_text(
                year,
                date.get(..4)
                    .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                    .unwrap_or("unknown"),
            );
            w.add_document(d)?;
            if (i + 1) % (n / 4).max(1) == 0 {
                w.commit()?;
            }
        }
        let build = start.elapsed().as_secs_f64();
        let before = bytes(&path);
        let segs = index
            .reader()?
            .searcher()
            .segment_readers()
            .iter()
            .map(|x| x.segment_id())
            .collect::<Vec<_>>();
        let m = Instant::now();
        if segs.len() > 1 {
            w.merge(&segs).wait()?;
        }
        let merge = m.elapsed().as_secs_f64();
        drop(w);
        let disk = bytes(&path);
        let reader = index.reader()?;
        let searcher = reader.searcher();
        let mut fields = vec![title];
        if mode != "title" {
            fields.push(short);
        }
        if mode == "prose" {
            fields.push(prose);
        }
        let mut parser = QueryParser::for_index(&index, fields);
        parser.set_field_boost(title, 4.0);
        let filter_row = rows
            .iter()
            .find(|r| {
                !text(&r["language"]).is_empty()
                    && text(&r["date"]).len() >= 4
                    && text(&r["title"]).is_ascii()
                    && text(&r["title"])
                        .split(|c: char| !c.is_ascii_alphabetic())
                        .any(|s| s.len() > 2)
            })
            .unwrap();
        let l = text(&filter_row["language"]);
        let date = text(&filter_row["date"]);
        let y = &date[..4];
        let term = text(&filter_row["title"])
            .split(|c: char| !c.is_ascii_alphabetic())
            .find(|s| s.len() > 2)
            .unwrap_or("book")
            .to_lowercase();
        let query_text = format!("music OR software OR book OR {term}");
        let mut times = vec![];
        let mut counts = vec![];
        let mut stable = true;
        let mut first_ms = 0.;
        // Separate concurrent title traffic; shared mmap/cache, no catalogue hydration.
        std::thread::scope(|scope| -> Result<()> {
            let traffic = scope.spawn(|| -> Result<usize> {
                let p = QueryParser::for_index(&index, vec![title]);
                for _ in 0..300 {
                    searcher.search(
                        &p.parse_query("music OR software OR book")?,
                        &TopDocs::with_limit(25).order_by_score(),
                    )?;
                }
                Ok(300)
            });
            for i in 0..300 {
                let q = parser.parse_query(&query_text)?;
                let filtered = i % 2 == 0;
                let q: Box<dyn Query> = if filtered {
                    Box::new(BooleanQuery::new(vec![
                        (Occur::Must, q),
                        (
                            Occur::Must,
                            Box::new(TermQuery::new(
                                Term::from_field_text(lang, &l),
                                IndexRecordOption::Basic,
                            )),
                        ),
                        (
                            Occur::Must,
                            Box::new(TermQuery::new(
                                Term::from_field_text(year, y),
                                IndexRecordOption::Basic,
                            )),
                        ),
                    ]))
                } else {
                    q
                };
                let t = Instant::now();
                let (hits, count) =
                    searcher.search(&q, &(TopDocs::with_limit(50).order_by_score(), Count))?;
                let ms = t.elapsed().as_secs_f64() * 1000.;
                if i == 0 {
                    first_ms = ms;
                }
                times.push(ms);
                if i < 2 {
                    counts.push(count);
                }
                let again = searcher.search(&q, &TopDocs::with_limit(50).order_by_score())?;
                stable &= hits == again;
                let page2 = searcher
                    .search(&q, &TopDocs::with_limit(25).and_offset(25).order_by_score())?;
                stable &= page2 == hits.iter().skip(25).cloned().collect::<Vec<_>>();
            }
            assert_eq!(traffic.join().unwrap()?, 300);
            Ok(())
        })?;
        assert!(stable);
        assert!(counts[0] > 0 && counts[1] >= counts[0]);
        println!(
            "{}",
            json!({"mode":mode,"query":query_text,"rows":n,"unique_source_rows":rows.len(),"build_seconds":build,"explicit_merge_seconds":merge,"disk_before_merge":before,"disk_bytes":disk,"two_generation_estimate_bytes":disk*2,"first_search_ms_cache_not_flushed":first_ms,"mixed_warm_p50_ms":percentile(&mut times,0.5),"mixed_warm_p95_ms":percentile(&mut times,0.95),"mixed_warm_p99_ms":percentile(&mut times,0.99),"filtered_count":counts[0],"unfiltered_count":counts[1],"filter_language":l,"filter_year":y,"repeated_top50_stable":stable,"concurrent_title_queries":300,"library_queries":300})
        );
    }
    Ok(())
}
