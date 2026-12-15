//! Independent full-sweep acquisition. Never opens catalogue state or signing keys.
use crate::{
    scrape::{self, ScrapeRequest, ScrapeResponse, ScrapeTransport},
    Clock,
};
use anyhow::{bail, Context, Result};
use library_format::{
    snapshot_name, Counters, Field, Head, Reader, Row, SnapshotWriter, IDENTIFIER_BYTES, VERSION,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug)]
pub struct Options {
    pub library: PathBuf,
    pub query: String,
    pub scrape_url: String,
    pub prose: bool,
    pub page_size: u32,
    pub response_limit: u64,
    pub min_interval: Duration,
    pub user_agent: String,
    pub replace: bool,
    pub allow_shrink: bool,
    pub min_percent: u32,
}
impl Options {
    pub fn new(library: PathBuf) -> Self {
        Self {
            library,
            query: "*:*".into(),
            scrape_url: crate::options::DEFAULT_SCRAPE_URL.into(),
            prose: false,
            page_size: 10000,
            response_limit: 64 * 1024 * 1024,
            min_interval: Duration::from_secs(2),
            user_agent: crate::options::DEFAULT_USER_AGENT.into(),
            replace: false,
            allow_shrink: false,
            min_percent: 90,
        }
    }
    fn projection(&self) -> &str {
        if self.prose {
            "prose"
        } else {
            "short"
        }
    }
}
const SPOOL_LEVEL: i32 = 3;
#[derive(Default)]
pub struct Hooks {
    pub stop_after_pages: Option<u32>,
    pub stop_before_head: bool,
    pub stop_after_head: bool,
}
#[derive(Serialize, Deserialize)]
struct Sweep {
    version: u32,
    lineage: String,
    sweep: String,
    generation: u64,
    query: String,
    url: String,
    projection: String,
    page: u32,
    cursor: Option<String>,
    last: Option<String>,
    done: bool,
    counters: Counters,
    chain: String,
}
#[derive(Serialize, Deserialize)]
struct Page {
    rows: Vec<Row>,
}
fn random_id() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).map_err(|e| anyhow::anyhow!("random sweep identity: {e}"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}
pub(crate) fn sync_dir(p: &Path) -> Result<()> {
    File::open(p)?.sync_all()?;
    Ok(())
}
pub(crate) fn atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let temp = p.with_extension("tmp");
    let mut f = File::create(&temp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(temp, p)?;
    sync_dir(p.parent().context("missing parent")?)
}
fn save<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    atomic(p, &serde_json::to_vec(v)?)
}
fn load<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T> {
    let mut b = Vec::new();
    File::open(p)?
        .take(128 * 1024 * 1024 + 1)
        .read_to_end(&mut b)?;
    if b.len() > 128 * 1024 * 1024 {
        bail!("oversize library state");
    }
    Ok(serde_json::from_slice(&b)?)
}
fn cleanup(dir: &Path) -> Result<()> {
    let pages = dir.join("pages");
    if pages.exists() {
        fs::remove_dir_all(pages)?;
    }
    if dir.join("sweep.json").exists() {
        fs::remove_file(dir.join("sweep.json"))?;
    }
    sync_dir(dir)
}
/// Bounded production transport; unlike the canonical transport, never buffers an unlimited body.
pub struct Transport {
    client: reqwest::blocking::Client,
    limit: u64,
}
#[derive(Debug)]
struct Oversize;
impl std::fmt::Display for Oversize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "library response exceeds limit; resume with smaller --page-size"
        )
    }
}
impl std::error::Error for Oversize {}
impl Transport {
    pub fn new(limit: u64) -> Result<Self> {
        Ok(Self {
            client: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(120))
                .connect_timeout(Duration::from_secs(30))
                .build()?,
            limit,
        })
    }
}
impl ScrapeTransport for Transport {
    fn get(&mut self, r: &ScrapeRequest) -> Result<ScrapeResponse> {
        let response = self
            .client
            .get(r.url)
            .header("User-Agent", r.user_agent)
            .header("Cache-Control", r.cache_control)
            .header("Pragma", r.pragma)
            .send()?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_owned()))
            .collect();
        let mut body = Vec::new();
        response
            .take(self.limit.saturating_add(1))
            .read_to_end(&mut body)?;
        if body.len() as u64 > self.limit {
            return Err(Oversize.into());
        }
        Ok(ScrapeResponse {
            status,
            headers,
            body,
        })
    }
}
fn chain(previous: &str, bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(previous.as_bytes());
    h.update(bytes);
    format!("{:x}", h.finalize())
}
fn fields(s: &Sweep, attempt: u32) -> String {
    let mut names="identifier,btih,mediatype,collection,oai_updatedate,publicdate,addeddate,creator,subject,date,language".to_owned();
    if s.projection == "prose" {
        names.push_str(",description");
    }
    let mut hash = Sha256::new();
    for part in [
        &s.lineage,
        &s.sweep,
        &s.query,
        &s.page.to_string(),
        &attempt.to_string(),
    ] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    names.push_str(&format!(",l{:x}", hash.finalize()));
    names
}
fn parse_row(v: &serde_json::Value, prose: bool, c: &mut Counters) -> Option<Row> {
    let Some(id) = v
        .get("identifier")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty() && s.len() <= IDENTIFIER_BYTES)
    else {
        c.skipped_bad += 1;
        return None;
    };
    let Some(btih) = v
        .get("btih")
        .and_then(|x| x.as_str())
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        c.skipped_btih += 1;
        return None;
    };
    let mut hash = [0u8; 20];
    for (i, b) in hash.iter_mut().enumerate() {
        *b = u8::from_str_radix(&btih[i * 2..i * 2 + 2], 16).ok()?;
    }
    let row = Row {
        identifier: id.into(),
        btih: hash,
        source_updated: Field::source(v.get("oai_updatedate"), true),
        creator: Field::source(v.get("creator"), true),
        subject: Field::source(v.get("subject"), true),
        date: Field::source(v.get("date"), true),
        language: Field::source(v.get("language"), true),
        description: Field::description(v.get("description"), prose),
    };
    c.observe(&row);
    Some(row)
}
pub fn run<T: ScrapeTransport, C: Clock>(
    o: &Options,
    t: &mut T,
    c: &mut C,
    h: &Hooks,
) -> Result<Head> {
    if !(1..=10000).contains(&o.page_size)
        || o.response_limit == 0
        || o.response_limit > 128 * 1024 * 1024
        || o.min_percent > 100
    {
        bail!("invalid library bounds");
    }
    fs::create_dir_all(&o.library)?;
    if let Some(parent) = o.library.canonicalize()?.parent() {
        sync_dir(parent)?;
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(o.library.join("writer.lock"))?;
    lock.try_lock().context("library writer already locked")?;
    let installed = if o.library.join("library.json").exists() {
        Some(Reader::open(&o.library)?.head)
    } else {
        None
    };
    let checkpoint = o.library.join("sweep.json");
    let mut sweep: Sweep = if checkpoint.exists() {
        let s: Sweep = load(&checkpoint)?;
        // A sweep whose snapshot is already installed only needs its leftovers removed,
        // whatever format wrote them.
        if s.version != VERSION && installed.as_ref().is_some_and(|head| head.sweep == s.sweep) {
            cleanup(&o.library)?;
            return Ok(installed.unwrap());
        }
        if s.version != VERSION {
            bail!(
                "library checkpoint has format version {}, this crawler writes {}; start in a clean directory",
                s.version,
                VERSION
            );
        }
        if s.sweep.is_empty() || !s.sweep.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("invalid library checkpoint");
        }
        if s.url != o.scrape_url || s.query != o.query || s.projection != o.projection() {
            bail!("incompatible library resume inputs; move directory aside to restart");
        }
        if installed.as_ref().is_some_and(|head| head.sweep == s.sweep) {
            cleanup(&o.library)?;
            return Ok(installed.unwrap());
        }
        s
    } else {
        if installed
            .as_ref()
            .is_some_and(|head| head.query != o.query || head.projection != o.projection())
            && !o.replace
        {
            bail!("library query/projection changed; use --replace");
        }
        let lineage = match &installed {
            Some(head) if !o.replace => head.lineage.clone(),
            _ => random_id()?,
        };
        let s = Sweep {
            version: VERSION,
            lineage,
            sweep: random_id()?,
            generation: installed.as_ref().map_or(Ok(1), |v| {
                v.generation.checked_add(1).context("generation overflow")
            })?,
            query: o.query.clone(),
            url: o.scrape_url.clone(),
            projection: o.projection().into(),
            page: 0,
            cursor: None,
            last: None,
            done: false,
            counters: Counters::default(),
            chain: String::new(),
        };
        save(&checkpoint, &s)?;
        s
    };
    let pages = o.library.join("pages");
    fs::create_dir_all(&pages)?;
    sync_dir(&o.library)?;
    // Any page not covered by the checkpoint is an uncommitted tail.
    for entry in fs::read_dir(&pages)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(n) = name
            .strip_suffix(".json.zst")
            .and_then(|n| n.parse::<u32>().ok())
        {
            if n >= sweep.page {
                fs::remove_file(entry.path())?;
            }
        }
    }
    let mut last_start = None;
    while !sweep.done {
        let mut accepted = None;
        for rejection in 0..8 {
            let url = scrape::scrape_url(
                &o.scrape_url,
                &o.query,
                o.page_size,
                sweep.cursor.as_deref(),
                &fields(&sweep, rejection),
            );
            let mut response = None;
            for retry in 0..8 {
                if let Some(start) = last_start {
                    let wait = o.min_interval.as_millis() as u64;
                    let elapsed = c.monotonic_ms().saturating_sub(start);
                    if elapsed < wait {
                        c.sleep(Duration::from_millis(wait - elapsed));
                    }
                }
                last_start = Some(c.monotonic_ms());
                let r = t.get(&ScrapeRequest {
                    url: &url,
                    user_agent: &o.user_agent,
                    cache_control: scrape::CACHE_CONTROL,
                    pragma: scrape::PRAGMA,
                });
                let delay = match r {
                    Err(e) if e.downcast_ref::<Oversize>().is_some() => return Err(e),
                    Err(e) => {
                        if retry == 7 {
                            return Err(e);
                        }
                        scrape::backoff_delay(retry)
                    }
                    Ok(r) => {
                        if r.body.len() as u64 > o.response_limit {
                            return Err(Oversize.into());
                        }
                        if r.status == 429 || r.status >= 500 {
                            let delay = r
                                .headers
                                .iter()
                                .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
                                .and_then(|(_, v)| v.parse::<u64>().ok())
                                .map(Duration::from_secs)
                                .unwrap_or_else(|| scrape::backoff_delay(retry));
                            if retry == 7 {
                                bail!("library HTTP retries exhausted: {}", r.status);
                            }
                            delay
                        } else if r.status >= 400 {
                            bail!("library HTTP {}", r.status);
                        } else {
                            response = Some(r);
                            break;
                        }
                    }
                };
                c.sleep(delay);
            }
            let r = response.context("missing library response")?;
            let checked = (|| -> Result<_> {
                let p = scrape::parse_page(&r.body)?;
                if p.items.len() > o.page_size as usize {
                    bail!("page exceeds requested count");
                }
                scrape::check_page(&p.items, &o.query)?;
                let last =
                    scrape::check_order(&p.items, sweep.last.as_deref(), p.cursor.as_deref())?;
                Ok((p, last))
            })();
            match checked {
                Ok(p) => {
                    accepted = Some(p);
                    break;
                }
                Err(e) => {
                    if rejection == 7 {
                        return Err(e.context("library rejected page after eight attempts"));
                    }
                    c.sleep(scrape::backoff_delay(rejection));
                }
            }
        }
        let (p, last) = accepted.context("no accepted library page")?;
        let mut rows = Vec::new();
        for v in &p.items {
            if let Some(row) = parse_row(v, o.prose, &mut sweep.counters) {
                rows.push(row);
            }
        }
        let page_bytes = serde_json::to_vec(&Page { rows })?;
        // The chain covers decoded bytes; only the stored form is compressed.
        atomic(
            &pages.join(format!("{:08}.json.zst", sweep.page)),
            &zstd::encode_all(&page_bytes[..], SPOOL_LEVEL)?,
        )?;
        sweep.chain = chain(&sweep.chain, &page_bytes);
        sweep.page += 1;
        sweep.done = p.cursor.is_none();
        sweep.cursor = p.cursor;
        if last.is_some() {
            sweep.last = last;
        }
        save(&checkpoint, &sweep)?;
        if h.stop_after_pages.is_some_and(|n| sweep.page >= n) {
            bail!("library test stop after checkpoint");
        }
    }
    let snapshots = o.library.join("snapshots");
    fs::create_dir_all(&snapshots)?;
    sync_dir(&o.library)?;
    let name = snapshot_name(VERSION, &sweep.sweep).context("snapshot name")?;
    let tmp = snapshots.join(format!("{}.tmp", sweep.sweep));
    let mut writer = SnapshotWriter::compressed(File::create(&tmp)?)?;
    let mut checked_chain = String::new();
    for n in 0..sweep.page {
        let path = pages.join(format!("{n:08}.json.zst"));
        let mut bytes = Vec::new();
        zstd::Decoder::new(File::open(path)?)?
            .take(128 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 128 * 1024 * 1024 {
            bail!("oversize library spool");
        }
        checked_chain = chain(&checked_chain, &bytes);
        let page: Page = serde_json::from_slice(&bytes)?;
        for row in page.rows {
            writer.push(&row)?;
        }
    }
    if checked_chain != sweep.chain {
        bail!("library spool checksum mismatch");
    }
    let (rows, bytes, sha256) = writer.finish()?;
    if !o.allow_shrink
        && installed.as_ref().is_some_and(|head| {
            u128::from(rows) * 100 < u128::from(head.rows) * u128::from(o.min_percent)
        })
    {
        bail!("library shrink guard refused; resume with --allow-shrink");
    }
    fs::rename(tmp, snapshots.join(&name))?;
    sync_dir(&snapshots)?;
    let head = Head {
        version: VERSION,
        lineage: sweep.lineage,
        sweep: sweep.sweep,
        generation: sweep.generation,
        query: sweep.query,
        projection: sweep.projection,
        file: name,
        rows,
        bytes,
        sha256,
        counters: sweep.counters,
    };
    Reader::from_head(&o.library, head.clone())?;
    if h.stop_before_head {
        bail!("library test stop before head");
    }
    save(&o.library.join("library.json"), &head)?;
    if h.stop_after_head {
        bail!("library test stop after head");
    }
    cleanup(&o.library)?;
    Ok(head)
}
