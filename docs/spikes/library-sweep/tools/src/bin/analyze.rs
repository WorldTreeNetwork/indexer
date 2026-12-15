//! Offline analysis of recorded raw scrape pages with the production normalization.
//!
//! Input: a plan file of `n<TAB>label<TAB>projection` lines naming accepted raw
//! pages (`raw/NNNNNN.json.gz`). Output: stats JSON on stdout and, for the short
//! projection, `identifier<TAB>btih<TAB>mediatype<TAB>addeddate<TAB>oai<TAB>label`.
use anyhow::{Context, Result};
use library_format::{language, Field, Row};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufWriter, Read, Write};

#[derive(Default)]
struct FieldStat {
    present: u64,
    malformed: u64,
    clipped: u64,
    multi: u64,
    bytes: u64,
}
#[derive(Default)]
struct Stat {
    rows: u64,
    skipped_btih: u64,
    skipped_bad: u64,
    fields: BTreeMap<&'static str, FieldStat>,
    year_known: u64,
    date_present_no_year: u64,
    language_known: u64,
    language_present_unmapped: u64,
    oai_present: u64,
    snapshot_bytes: u64,
    desc_raw: Vec<u32>,
    desc_plain_clipped: u64,
}
fn quantiles(v: &mut [u32]) -> Value {
    if v.is_empty() {
        return json!(null);
    }
    v.sort_unstable();
    let q = |p: f64| v[((v.len() - 1) as f64 * p) as usize];
    json!({"n": v.len(), "p50": q(0.5), "p90": q(0.9), "p99": q(0.99), "p999": q(0.999), "max": v[v.len()-1],
        "over_4096": v.iter().filter(|&&x| x > 4096).count(), "sum": v.iter().map(|&x| x as u64).sum::<u64>()})
}
fn short_digest(row: &Row) -> String {
    serde_json::to_string(&(&row.creator.values, &row.subject.values, &row.date.values, &row.language.values)).unwrap()
}
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let work = std::path::PathBuf::from(args.next().context("analyze WORK PLAN IDS_OUT")?);
    let plan = args.next().context("plan")?;
    let ids_out = args.next().context("ids out")?;
    let mut ids = BufWriter::new(std::fs::File::create(ids_out)?);
    let mut stats: BTreeMap<(String, String, String), Stat> = BTreeMap::new();
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    let mut short: HashMap<(String, String), ([u8; 20], String)> = HashMap::new();
    let mut unmapped: HashMap<String, u64> = HashMap::new();
    let mut bad_dates: HashMap<String, u64> = HashMap::new();
    let mut duplicates = 0u64;
    let mut pair = BTreeMap::from([("prose_only", 0u64), ("btih_changed", 0), ("short_fields_changed", 0), ("matched", 0)]);
    let mut lines: Vec<String> = std::io::BufReader::new(std::fs::File::open(plan)?).lines().collect::<std::io::Result<_>>()?;
    lines.sort_by_key(|l| l.split('\t').nth(2).map(|p| p != "short"));
    for line in lines {
        let mut parts = line.split('\t');
        let (n, label, projection) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
        let kind = if label.starts_with("day-") { "days" } else { label };
        let group = label.trim_end_matches("-short").trim_end_matches("-prose").to_owned();
        let mut body = Vec::new();
        flate2::read::GzDecoder::new(std::fs::File::open(work.join("raw").join(format!("{:0>6}.json.gz", n)))?).read_to_end(&mut body)?;
        let page: Value = serde_json::from_slice(&body)?;
        for v in page["items"].as_array().context("items")? {
            let medium = v.get("mediatype").and_then(|x| x.as_str()).unwrap_or("(none)").to_owned();
            let s = stats.entry((kind.to_owned(), projection.to_owned(), medium.clone())).or_default();
            let Some(id) = v.get("identifier").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) else { s.skipped_bad += 1; continue; };
            let Some(btih) = v.get("btih").and_then(|x| x.as_str()).filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())) else { s.skipped_btih += 1; continue; };
            if !seen.insert((group.clone(), projection.to_owned(), id.to_owned())) { duplicates += 1; continue; }
            let mut hash = [0u8; 20];
            for (i, b) in hash.iter_mut().enumerate() { *b = u8::from_str_radix(&btih[i * 2..i * 2 + 2], 16)?; }
            let prose = projection == "prose";
            let row = Row {
                identifier: id.into(), btih: hash,
                source_updated: Field::source(v.get("oai_updatedate"), true),
                creator: Field::source(v.get("creator"), true),
                subject: Field::source(v.get("subject"), true),
                date: Field::source(v.get("date"), true),
                language: Field::source(v.get("language"), true),
                description: Field::description(v.get("description"), prose),
            };
            s.rows += 1;
            s.oai_present += u64::from(row.source_updated.present);
            s.snapshot_bytes += serde_json::to_vec(&row)?.len() as u64 + 1;
            for (name, f) in [("creator", &row.creator), ("subject", &row.subject), ("date", &row.date), ("language", &row.language), ("description", &row.description)] {
                let fs = s.fields.entry(name).or_default();
                fs.present += u64::from(f.present); fs.malformed += u64::from(f.malformed); fs.clipped += u64::from(f.clipped);
                fs.multi += u64::from(f.values.len() > 1); fs.bytes += f.values.iter().map(|x| x.len() as u64).sum::<u64>();
            }
            let year = row.year();
            s.year_known += u64::from(year.is_some());
            if row.date.present && year.is_none() {
                s.date_present_no_year += 1;
                if !prose { let shape: String = row.date.values.join("|").chars().take(40).map(|c| if c.is_ascii_digit() { '9' } else { c }).collect(); *bad_dates.entry(shape).or_default() += 1; }
            }
            let langs = row.languages();
            s.language_known += u64::from(!langs.is_empty());
            if row.language.present && langs.is_empty() { s.language_present_unmapped += 1; }
            if !prose { for raw in &row.language.values { if language::code(raw).is_none() { *unmapped.entry(raw.chars().take(48).collect()).or_default() += 1; } } }
            if prose {
                if let Some(d) = v.get("description") {
                    let raw_len = match d { Value::String(x) => x.len(), other => other.to_string().len() };
                    s.desc_raw.push(raw_len.min(u32::MAX as usize) as u32);
                }
                s.desc_plain_clipped += u64::from(row.description.clipped);
                match short.get(&(group.clone(), id.to_owned())) {
                    None => *pair.get_mut("prose_only").unwrap() += 1,
                    Some((b, _)) if *b != hash => *pair.get_mut("btih_changed").unwrap() += 1,
                    Some((_, d)) if *d != short_digest(&row) => *pair.get_mut("short_fields_changed").unwrap() += 1,
                    _ => *pair.get_mut("matched").unwrap() += 1,
                }
            } else {
                let added = v.get("addeddate").and_then(|x| x.as_str()).unwrap_or("");
                let oai = match v.get("oai_updatedate") { Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).max().unwrap_or(""), Some(Value::String(x)) => x.as_str(), _ => "" };
                writeln!(ids, "{id}\t{btih}\t{medium}\t{added}\t{oai}\t{group}")?;
                short.insert((group.clone(), id.to_owned()), (hash, short_digest(&row)));
            }
        }
    }
    let short_total = short.len() as u64;
    let mut out = Vec::new();
    for ((kind, projection, medium), mut s) in stats {
        let fields: BTreeMap<_, _> = s.fields.iter().map(|(k, f)| (*k, json!({"present": f.present, "malformed": f.malformed, "clipped": f.clipped, "multivalued": f.multi, "value_bytes": f.bytes}))).collect();
        out.push(json!({"kind": kind, "projection": projection, "mediatype": medium, "rows": s.rows, "skipped_btih": s.skipped_btih, "skipped_bad": s.skipped_bad,
            "fields": fields, "year_known": s.year_known, "date_present_no_year": s.date_present_no_year, "language_known": s.language_known,
            "language_present_unmapped": s.language_present_unmapped, "oai_present": s.oai_present, "snapshot_bytes": s.snapshot_bytes,
            "description_raw_bytes": quantiles(&mut s.desc_raw), "description_clipped_after_html": s.desc_plain_clipped}));
    }
    let top = |m: HashMap<String, u64>| { let mut v: Vec<_> = m.into_iter().collect(); v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0))); let total: u64 = v.iter().map(|x| x.1).sum(); let distinct = v.len(); v.truncate(40); json!({"distinct": distinct, "total": total, "top": v}) };
    println!("{}", serde_json::to_string_pretty(&json!({"strata": out, "duplicates_dropped": duplicates, "short_rows": short_total, "pairing": pair,
        "unmapped_language_values": top(unmapped), "unparsed_date_shapes": top(bad_dates)}))?);
    Ok(())
}
