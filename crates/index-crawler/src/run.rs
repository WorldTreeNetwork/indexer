//! `full`, `refresh`, and `rollup`.

use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use index_format::{BuildConfig, Manifest, SignedManifest, SigningKey};
use index_server::store;

use crate::clock::Clock;
use crate::options::{Mode, Options};
use crate::publish::{self, below_min, public_hex};
use crate::records::{self, Skip, StoredRecord};
use crate::scrape::{self, backoff_delay, ScrapeRequest, ScrapeTransport, CACHE_CONTROL, PRAGMA};
use crate::sort;
use crate::state::{self, Catalog, Crawl};

#[derive(Default)]
pub struct Hooks {
    pub on_locked: Option<Box<dyn FnMut() + Send>>,
    /// Return after this many pages have been checkpointed.
    pub stop_after_pages: Option<u32>,
    /// Return after the sort plan is durable and before packs are written.
    pub stop_before_publish: bool,
    /// Return after this many segments have been committed in this call.
    pub stop_after_segments: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub pages: u32,
    pub records: u64,
    pub skipped_bad: u64,
    pub skipped_no_btih: u64,
    pub skipped_oversize: u64,
    pub published: bool,
    pub rolled_up: bool,
}

pub fn run<T: ScrapeTransport, C: Clock>(
    opts: &Options,
    key: &SigningKey,
    transport: &mut T,
    clock: &mut C,
    hooks: &mut Hooks,
) -> Result<Report> {
    if opts.page_size == 0 {
        bail!("page size must be at least 1");
    }
    if opts.max_entries == 0 {
        bail!("max_entries must be at least 1");
    }
    let cfg = BuildConfig {
        chunk_size: opts.chunk_size,
        max_entries: opts.max_entries,
    };
    cfg.validate()
        .map_err(|e| anyhow!("bad build config: {e}"))?;
    state::distinct_dirs(&opts.data, &opts.state)?;

    if opts.mode == Mode::Rollup {
        let catalog = state::load_catalog(&opts.state)?
            .context("rollup requires a catalog from a published full")?;
        check_key(&catalog, key)?;
        if opts.chunk_size != catalog.chunk_size || opts.max_entries != catalog.max_entries {
            bail!("chunk size and max_entries must match the catalog");
        }
        let rolled = publish::rollup(
            &opts.data,
            &opts.state,
            key,
            cfg,
            catalog.base_segments,
            &mut hooks.on_locked,
            clock.now_unix(),
        )?;
        return Ok(Report {
            pages: 0,
            records: 0,
            skipped_bad: 0,
            skipped_no_btih: 0,
            skipped_oversize: 0,
            published: rolled,
            rolled_up: rolled,
        });
    }

    let mut catalog = state::load_catalog(&opts.state)?;
    let installed = load_installed(&opts.data, key)?;
    let query = match opts.mode {
        Mode::Full => prepare_full(
            opts,
            key,
            catalog.as_ref(),
            installed.as_ref().map(|(_, m)| m),
        )?,
        Mode::Refresh => prepare_refresh(
            opts,
            key,
            catalog.as_ref(),
            installed.as_ref().map(|(_, m)| m),
        )?,
        Mode::Rollup => unreachable!("rollup returned above"),
    };

    let mut crawl = state::load_crawl(&opts.state)?;
    if crawl.as_ref().is_some_and(|c| c.published) {
        state::clear_resume(&opts.state)?;
        crawl = None;
    }
    let mut crawl = if let Some(existing) = crawl {
        if existing.mode != state::mode_name(opts.mode) {
            bail!(
                "in-progress {} crawl is in this state directory; delete it to start {}",
                existing.mode,
                state::mode_name(opts.mode)
            );
        }
        if existing.query != query
            || existing.scrape_url != opts.scrape_url
            || existing.page_size != opts.page_size
        {
            bail!("in-progress crawl used a different query or page size; delete the state directory to start over");
        }
        if existing.chunk_size != opts.chunk_size || existing.max_entries != opts.max_entries {
            bail!("in-progress crawl used a different chunk size or max_entries; delete the state directory to start over");
        }
        state::delete_uncheckpointed_pages(&opts.state, existing.next_page)?;
        existing
    } else {
        state::clear_resume(&opts.state)?;
        let fresh = Crawl::fresh(
            opts.mode,
            &query,
            &opts.scrape_url,
            opts.page_size,
            opts.chunk_size,
            opts.max_entries,
        );
        state::save_crawl(&opts.state, &fresh)?;
        fresh
    };

    let mut last_request: Option<u64> = None;
    while !crawl.fetch_done {
        let mut failures = 0u32;
        loop {
            // The attempt is part of the fields token. HTTP retries inside
            // fetch_body repeat this URL; a rejected page returns here.
            let fields = scrape::fields_header(&crawl.query, crawl.next_page, failures);
            let url = scrape::scrape_url(
                &crawl.scrape_url,
                &crawl.query,
                crawl.page_size,
                crawl.cursor.as_deref(),
                &fields,
            );
            let body = fetch_body(
                transport,
                clock,
                &mut last_request,
                opts.min_interval,
                &url,
                &opts.user_agent,
            )?;
            match accept_page(
                &body,
                crawl.prev_last_id.as_deref(),
                opts.chunk_size,
                &crawl.query,
            ) {
                Ok(accepted) => {
                    state::write_page(
                        &state::page_path(&opts.state, crawl.next_page),
                        &accepted.records,
                    )?;
                    crawl.next_page += 1;
                    if let Some(last) = accepted.last_id {
                        crawl.prev_last_id = Some(last);
                    }
                    let fetch_done = accepted.cursor.is_none();
                    crawl.cursor = accepted.cursor;
                    crawl.skipped_bad += accepted.skipped_bad;
                    crawl.skipped_no_btih += accepted.skipped_no_btih;
                    crawl.skipped_oversize += accepted.skipped_oversize;
                    crawl.max_updated_unix = crawl.max_updated_unix.max(accepted.max_updated);
                    if fetch_done {
                        crawl.fetch_done = true;
                    }
                    state::save_crawl(&opts.state, &crawl)?;
                    if hooks.stop_after_pages == Some(crawl.next_page) {
                        bail!("stopped after checkpoint {}", crawl.next_page);
                    }
                    break;
                }
                Err(reason) => {
                    failures += 1;
                    if failures >= 8 {
                        bail!("page rejected after 8 attempts: {reason}");
                    }
                    clock.sleep(backoff_delay(failures - 1));
                }
            }
        }
    }

    let plan = sort::ensure_sorted(&opts.state, crawl.next_page, opts.sort_budget)?;
    if hooks.stop_before_publish {
        bail!("stopped before publish");
    }
    let (records, max_updated) = publish::count_sorted(&opts.state, &plan)?;
    if opts.mode == Mode::Refresh && records == 0 {
        crawl.published = true;
        state::save_crawl(&opts.state, &crawl)?;
        return Ok(report_from(&crawl, records, false, false));
    }
    if opts.mode == Mode::Full {
        let old = installed
            .as_ref()
            .map(|(_, m)| publish::manifest_record_count(m))
            .unwrap_or(0);
        if below_min(old, records, opts.min_percent) && !opts.allow_shrink {
            bail!(
                "refusing to publish {records} records over {old}; below {}% of the installed index (pass --allow-shrink to override)",
                opts.min_percent
            );
        }
        // `below_min` is false whenever `old` is 0, including an installed
        // manifest that lists no records. The floor is that complement.
        if old == 0 {
            if let Some(floor) = opts.min_records {
                if records < floor {
                    bail!(
                        "refusing to publish {records} records; below --min-records {floor} and the installed index has no record count for the percent guard"
                    );
                }
            }
        }
    }
    let created_unix = if let Some(emit) = state::load_emit(&opts.state)? {
        emit.created_unix
    } else if let Some(t) = crawl.created_unix {
        t
    } else {
        let t = clock.now_unix();
        crawl.created_unix = Some(t);
        state::save_crawl(&opts.state, &crawl)?;
        t
    };
    let segments = publish::emit_and_install(
        &opts.data,
        &opts.state,
        opts.mode,
        cfg,
        created_unix,
        records,
        key,
        &installed,
        &plan,
        &mut hooks.on_locked,
        hooks.stop_after_segments,
    )?;
    let mut catalog = catalog.take().unwrap_or(Catalog {
        query: opts.query.clone(),
        chunk_size: opts.chunk_size,
        max_entries: opts.max_entries,
        public_key: public_hex(key),
        watermark_unix: 0,
        base_segments: 0,
    });
    catalog.public_key = public_hex(key);
    catalog.watermark_unix = catalog.watermark_unix.max(max_updated);
    if opts.mode == Mode::Full {
        catalog.query = opts.query.clone();
        catalog.chunk_size = opts.chunk_size;
        catalog.max_entries = opts.max_entries;
        catalog.base_segments = u32::try_from(segments.len()).context("too many base segments")?;
    }
    state::save_catalog(&opts.state, &catalog)?;
    crawl.published = true;
    state::save_crawl(&opts.state, &crawl)?;

    let mut rolled_up = false;
    if opts.mode == Mode::Refresh && opts.rollup_after > 0 {
        let delta = segments
            .len()
            .saturating_sub(catalog.base_segments as usize);
        if delta >= opts.rollup_after as usize {
            rolled_up = publish::rollup(
                &opts.data,
                &opts.state,
                key,
                cfg,
                catalog.base_segments,
                &mut hooks.on_locked,
                clock.now_unix(),
            )?;
        }
    }
    Ok(report_from(&crawl, records, true, rolled_up))
}

fn report_from(crawl: &Crawl, records: u64, published: bool, rolled_up: bool) -> Report {
    Report {
        pages: crawl.next_page,
        records,
        skipped_bad: crawl.skipped_bad,
        skipped_no_btih: crawl.skipped_no_btih,
        skipped_oversize: crawl.skipped_oversize,
        published,
        rolled_up,
    }
}

fn prepare_full(
    opts: &Options,
    key: &SigningKey,
    catalog: Option<&Catalog>,
    manifest: Option<&Manifest>,
) -> Result<String> {
    if let Some(catalog) = catalog {
        check_key(catalog, key)?;
        if catalog.query != opts.query && !opts.replace {
            bail!(
                "query differs from the catalog ({}); pass --replace to change it",
                catalog.query
            );
        }
    }
    if let Some(manifest) = manifest {
        if manifest.chunk_size != opts.chunk_size {
            bail!("chunk size does not match the installed manifest");
        }
    }
    Ok(opts.query.clone())
}

fn prepare_refresh(
    opts: &Options,
    key: &SigningKey,
    catalog: Option<&Catalog>,
    manifest: Option<&Manifest>,
) -> Result<String> {
    let catalog = catalog.context("refresh requires a catalog from a published full")?;
    let manifest = manifest.context("refresh requires an installed manifest")?;
    check_key(catalog, key)?;
    if catalog.watermark_unix == 0 {
        bail!(
            "refresh refused: the catalog watermark is 0 (no parseable item timestamp); run full"
        );
    }
    if opts.chunk_size != catalog.chunk_size || opts.chunk_size != manifest.chunk_size {
        bail!("chunk size does not match the catalog and the installed manifest");
    }
    if opts.max_entries != catalog.max_entries {
        bail!("max_entries does not match the catalog");
    }
    let day = records::unix_to_date(
        catalog
            .watermark_unix
            .saturating_sub(opts.overlap.as_secs()),
    );
    Ok(format!("{} AND oai_updatedate:[{day} TO *]", catalog.query))
}

fn check_key(catalog: &Catalog, key: &SigningKey) -> Result<()> {
    if !catalog.public_key.eq_ignore_ascii_case(&public_hex(key)) {
        bail!("catalog public key does not match the signing key");
    }
    Ok(())
}

fn load_installed(
    data: &std::path::Path,
    key: &SigningKey,
) -> Result<Option<(SignedManifest, Manifest)>> {
    if !store::manifest_path(data).exists() {
        return Ok(None);
    }
    let pair = store::read_manifest(data, &key.verifying_key())
        .context("installed manifest was not signed by this key")?;
    Ok(Some(pair))
}

struct Accepted {
    records: Vec<StoredRecord>,
    last_id: Option<String>,
    cursor: Option<String>,
    skipped_bad: u64,
    skipped_no_btih: u64,
    skipped_oversize: u64,
    max_updated: u64,
}

fn accept_page(
    body: &[u8],
    prev_last: Option<&str>,
    chunk_size: u32,
    query: &str,
) -> std::result::Result<Accepted, String> {
    let parsed = scrape::parse_page(body).map_err(|e| e.to_string())?;
    let last_id = scrape::check_order(&parsed.items, prev_last, parsed.cursor.as_deref())
        .map_err(|e| e.to_string())?;
    scrape::check_page(&parsed.items, query).map_err(|e| e.to_string())?;
    let mut records = Vec::new();
    let mut skipped_bad = 0u64;
    let mut skipped_no_btih = 0u64;
    let mut skipped_oversize = 0u64;
    let mut max_updated = 0u64;
    for item in &parsed.items {
        match records::normalize_item(item, chunk_size) {
            Ok(rec) => {
                max_updated = max_updated.max(rec.updated_unix);
                records.push(rec);
            }
            Err(Skip::Bad) => skipped_bad += 1,
            Err(Skip::NoBtih) => skipped_no_btih += 1,
            Err(Skip::Oversize) => skipped_oversize += 1,
        }
    }
    Ok(Accepted {
        records,
        last_id,
        cursor: parsed.cursor,
        skipped_bad,
        skipped_no_btih,
        skipped_oversize,
        max_updated,
    })
}

fn fetch_body<T: ScrapeTransport, C: Clock>(
    transport: &mut T,
    clock: &mut C,
    last_request: &mut Option<u64>,
    min_interval: Duration,
    url: &str,
    user_agent: &str,
) -> Result<Vec<u8>> {
    let mut fallback = 0u32;
    for attempt in 1..=8 {
        pace(clock, last_request, min_interval);
        let request = ScrapeRequest {
            url,
            user_agent,
            cache_control: CACHE_CONTROL,
            pragma: PRAGMA,
        };
        match transport.get(&request) {
            Ok(resp) if resp.status == 200 => return Ok(resp.body),
            Ok(resp) if resp.status == 429 || (500..600).contains(&resp.status) => {
                if attempt == 8 {
                    bail!("scrape HTTP {} after 8 attempts", resp.status);
                }
                if let Some(secs) = scrape::retry_after_secs(&resp.headers) {
                    clock.sleep(Duration::from_secs(secs));
                } else {
                    clock.sleep(backoff_delay(fallback));
                    fallback += 1;
                }
            }
            Ok(resp) => bail!("scrape HTTP {} for {url}", resp.status),
            Err(err) => {
                if attempt == 8 {
                    return Err(err).context("scrape connection failed after 8 attempts");
                }
                clock.sleep(backoff_delay(fallback));
                fallback += 1;
            }
        }
    }
    bail!("scrape failed")
}

fn pace(clock: &mut impl Clock, last_request: &mut Option<u64>, min_interval: Duration) {
    let min_ms = u64::try_from(min_interval.as_millis()).unwrap_or(u64::MAX);
    if min_ms == 0 {
        return;
    }
    if let Some(prev) = *last_request {
        let elapsed = clock.monotonic_ms().saturating_sub(prev);
        if elapsed < min_ms {
            clock.sleep(Duration::from_millis(min_ms - elapsed));
        }
    }
    *last_request = Some(clock.monotonic_ms());
}
