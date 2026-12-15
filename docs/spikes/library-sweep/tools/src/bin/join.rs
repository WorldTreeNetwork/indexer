//! Walk the verified signed catalogue once and classify recorded sweep rows against it.
use anyhow::{Context, Result};
use index_format::{chunk::ChunkId, VerifyingKey};
use index_server::{ranked::entries::Merged, AppState};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;

const PUBLISHER: &str = "e762acb0882b36489dc43856061643c67b137291eb8edc381fc6ff860f146772";
struct Seen { btih: String, medium: String, added: String, oai: String, group: String, hit: bool }

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let data = std::path::PathBuf::from(args.next().context("join DATA IDS CUTOFF")?);
    let ids = args.next().context("ids")?;
    let cutoff = args.next().context("catalogue crawl cutoff date, e.g. 2026-12-01")?;
    let mut sweep: HashMap<String, Vec<Seen>> = HashMap::new();
    let mut full: BTreeMap<String, String> = BTreeMap::new(); // mediatype -> stratum group
    for line in std::io::BufReader::new(std::fs::File::open(ids)?).lines() {
        let line = line?;
        let p: Vec<&str> = line.split('\t').collect();
        if let Some(m) = p[5].strip_prefix("stratum-") { full.insert(m.to_owned(), p[5].to_owned()); }
        sweep.entry(p[0].to_owned()).or_default().push(Seen { btih: p[1].to_lowercase(), medium: p[2].into(), added: p[3].into(), oai: p[4].into(), group: p[5].into(), hit: false });
    }
    let key = ChunkId::from_hex(PUBLISHER).context("key")?;
    let state = AppState::open(&data, VerifyingKey::from_bytes(&key.0)?, 64)?;
    let snap = state.current();
    let mut walk = Merged::new(&snap)?;
    let mut catalogue: BTreeMap<String, u64> = BTreeMap::new();
    let mut out: BTreeMap<(String, String, &'static str), u64> = BTreeMap::new();
    let mut total = 0u64;
    let mut title_bytes = 0u64;
    while let Some((r, _)) = walk.next_record()? {
        total += 1;
        title_bytes += r.title.len() as u64;
        *catalogue.entry(r.mediatype.clone()).or_default() += 1;
        let hex: String = r.infohash.iter().map(|b| format!("{b:02x}")).collect();
        match sweep.get_mut(&r.identifier) {
            Some(rows) => for s in rows.iter_mut() {
                s.hit = true;
                let kind = if s.group.starts_with("day-") { "days".to_owned() } else { s.group.clone() };
                let class = if s.btih != hex { if s.oai.as_str() >= cutoff.as_str() { "mismatch_updated_after_cutoff" } else { "mismatch_not_updated_after_cutoff" } } else if s.medium != r.mediatype { "bound_mediatype_changed" } else { "bound" };
                *out.entry((kind, s.medium.clone(), class)).or_default() += 1;
            },
            None => if let Some(group) = full.get(&r.mediatype) { *out.entry((group.clone(), r.mediatype.clone(), "catalogue_record_absent_from_sweep")).or_default() += 1; },
        }
    }
    for rows in sweep.values() { for s in rows.iter().filter(|s| !s.hit) {
        let kind = if s.group.starts_with("day-") { "days".to_owned() } else { s.group.clone() };
        let class = if s.added.as_str() >= cutoff.as_str() { "orphan_added_after_cutoff" } else { "orphan_added_before_cutoff" };
        *out.entry((kind, s.medium.clone(), class)).or_default() += 1;
    } }
    let classes: Vec<_> = out.into_iter().map(|((kind, medium, class), n)| json!({"kind": kind, "mediatype": medium, "class": class, "rows": n})).collect();
    println!("{}", serde_json::to_string_pretty(&json!({"catalogue_records": total, "catalogue_title_bytes": title_bytes, "catalogue_by_mediatype": catalogue, "cutoff": cutoff, "classes": classes}))?);
    Ok(())
}
