//! Crawl state directory. The data directory is touched only by `Publisher`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::options::Mode;
use crate::records::{read_record, write_record, StoredRecord};

pub const PAGE_MAGIC: &[u8; 4] = b"IXPG";
pub const RUN_MAGIC: &[u8; 4] = b"IXRN";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Catalog {
    pub query: String,
    pub chunk_size: u32,
    pub max_entries: u32,
    pub public_key: String,
    pub watermark_unix: u64,
    pub base_segments: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Crawl {
    pub mode: String,
    pub query: String,
    pub scrape_url: String,
    pub page_size: u32,
    pub chunk_size: u32,
    pub max_entries: u32,
    pub next_page: u32,
    pub cursor: Option<String>,
    pub prev_last_id: Option<String>,
    pub fetch_done: bool,
    pub published: bool,
    pub created_unix: Option<u64>,
    pub skipped_bad: u64,
    pub skipped_no_btih: u64,
    pub skipped_oversize: u64,
    pub max_updated_unix: u64,
}

impl Crawl {
    pub fn fresh(
        mode: Mode,
        query: &str,
        scrape_url: &str,
        page_size: u32,
        chunk_size: u32,
        max_entries: u32,
    ) -> Self {
        Self {
            mode: mode_name(mode).to_string(),
            query: query.to_string(),
            scrape_url: scrape_url.to_string(),
            page_size,
            chunk_size,
            max_entries,
            next_page: 0,
            cursor: None,
            prev_last_id: None,
            fetch_done: false,
            published: false,
            created_unix: None,
            skipped_bad: 0,
            skipped_no_btih: 0,
            skipped_oversize: 0,
            max_updated_unix: 0,
        }
    }
}

pub fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Full => "full",
        Mode::Refresh => "refresh",
        Mode::Rollup => "rollup",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChunkFile {
    pub root: String,
    pub sha1: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SegFile {
    pub seq: u64,
    pub min_id: String,
    pub max_id: String,
    pub record_count: u32,
    pub stream_len: u64,
    pub dir_offset: u64,
    pub dir_len: u64,
    pub chunks: Vec<ChunkFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Emit {
    pub consumed: u64,
    pub next_seq: u64,
    pub created_unix: u64,
    pub segments: Vec<SegFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SortPlan {
    pub budget: u64,
    pub pages: u32,
    pub runs: Vec<u32>,
}

pub fn catalog_path(state: &Path) -> PathBuf {
    state.join("catalog.json")
}
pub fn crawl_path(state: &Path) -> PathBuf {
    state.join("crawl.json")
}
pub fn emit_path(state: &Path) -> PathBuf {
    state.join("emit.json")
}
pub fn pages_dir(state: &Path) -> PathBuf {
    state.join("pages")
}
pub fn runs_dir(state: &Path) -> PathBuf {
    state.join("runs")
}
pub fn plan_path(state: &Path) -> PathBuf {
    runs_dir(state).join("plan.json")
}
pub fn rollup_tmp(state: &Path) -> PathBuf {
    state.join("rollup.tmp")
}

pub fn page_path(state: &Path, index: u32) -> PathBuf {
    pages_dir(state).join(format!("{index:08}.page"))
}

pub fn run_path(state: &Path, index: u32) -> PathBuf {
    runs_dir(state).join(format!("{index:08}.run"))
}

pub fn load_catalog(state: &Path) -> Result<Option<Catalog>> {
    load_json(&catalog_path(state))
}

pub fn save_catalog(state: &Path, catalog: &Catalog) -> Result<()> {
    store_json(&catalog_path(state), catalog)
}

pub fn load_crawl(state: &Path) -> Result<Option<Crawl>> {
    load_json(&crawl_path(state))
}

pub fn save_crawl(state: &Path, crawl: &Crawl) -> Result<()> {
    store_json(&crawl_path(state), crawl)
}

pub fn load_emit(state: &Path) -> Result<Option<Emit>> {
    load_json(&emit_path(state))
}

pub fn save_emit(state: &Path, emit: &Emit) -> Result<()> {
    store_json(&emit_path(state), emit)
}

pub fn load_plan(state: &Path) -> Result<Option<SortPlan>> {
    load_json(&plan_path(state))
}

pub fn save_plan(state: &Path, plan: &SortPlan) -> Result<()> {
    store_json(&plan_path(state), plan)
}

fn load_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let value =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    Ok(Some(value))
}

fn store_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).context("encoding state json")?;
    atomic_write(path, &bytes).with_context(|| format!("writing {}", path.display()))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = tmp_sibling(path);
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
    Ok(())
}

fn tmp_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("state");
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{name}.tmp"))
}

pub fn sync_dir(dir: &Path) {
    if let Ok(f) = File::open(dir) {
        let _ = f.sync_all();
    }
}

pub fn write_page(path: &Path, records: &[StoredRecord]) -> Result<()> {
    write_framed(path, PAGE_MAGIC, records).with_context(|| format!("writing {}", path.display()))
}

pub fn read_page(path: &Path) -> Result<Vec<StoredRecord>> {
    read_framed(path, PAGE_MAGIC).with_context(|| format!("reading {}", path.display()))
}

pub fn write_run(path: &Path, records: &[StoredRecord]) -> io::Result<()> {
    write_framed(path, RUN_MAGIC, records)
}

pub fn read_run_count(path: &Path) -> io::Result<u32> {
    let mut f = File::open(path)?;
    let mut magic = [0u8; 4];
    io::Read::read_exact(&mut f, &mut magic)?;
    if &magic != RUN_MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad run magic"));
    }
    let mut ver = [0u8; 1];
    io::Read::read_exact(&mut f, &mut ver)?;
    if ver[0] != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "bad run version",
        ));
    }
    let mut n = [0u8; 4];
    io::Read::read_exact(&mut f, &mut n)?;
    Ok(u32::from_le_bytes(n))
}

fn write_framed(path: &Path, magic: &[u8; 4], records: &[StoredRecord]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = tmp_sibling(path);
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(magic)?;
        f.write_all(&[1])?;
        let n = u32::try_from(records.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "too many records"))?;
        f.write_all(&n.to_le_bytes())?;
        for rec in records {
            write_record(&mut f, rec)?;
        }
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
    Ok(())
}

fn read_framed(path: &Path, magic: &[u8; 4]) -> io::Result<Vec<StoredRecord>> {
    let mut f = File::open(path)?;
    let mut got = [0u8; 4];
    io::Read::read_exact(&mut f, &mut got)?;
    if &got != magic {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad page magic"));
    }
    let mut ver = [0u8; 1];
    io::Read::read_exact(&mut f, &mut ver)?;
    if ver[0] != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "bad page version",
        ));
    }
    let mut n = [0u8; 4];
    io::Read::read_exact(&mut f, &mut n)?;
    let n = u32::from_le_bytes(n);
    if n > 10_000_000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "too many records",
        ));
    }
    let mut out = Vec::with_capacity(n as usize);
    for _ in 0..n {
        out.push(read_record(&mut f)?);
    }
    Ok(out)
}

/// Delete page files at or past the checkpoint, and any page tmp files.
pub fn delete_uncheckpointed_pages(state: &Path, next_page: u32) -> Result<()> {
    let dir = pages_dir(state);
    if !dir.exists() {
        return Ok(());
    }
    for ent in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let ent = ent?;
        let name = ent.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name.ends_with(".tmp") {
            let _ = fs::remove_file(ent.path());
            continue;
        }
        if let Some(idx) = name
            .strip_suffix(".page")
            .and_then(|s| s.parse::<u32>().ok())
        {
            if idx >= next_page {
                fs::remove_file(ent.path())
                    .with_context(|| format!("removing {}", ent.path().display()))?;
            }
        }
    }
    Ok(())
}

pub fn clear_resume(state: &Path) -> Result<()> {
    for path in [crawl_path(state), emit_path(state), rollup_tmp(state)] {
        if path.exists() {
            fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
    }
    clear_files(&pages_dir(state))?;
    clear_files(&runs_dir(state))?;
    Ok(())
}

pub fn clear_files(dir: &Path) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for ent in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let ent = ent?;
        if ent.file_type().map(|t| t.is_file()).unwrap_or(false) {
            fs::remove_file(ent.path())
                .with_context(|| format!("removing {}", ent.path().display()))?;
        }
    }
    Ok(())
}

pub fn distinct_dirs(data: &Path, state: &Path) -> Result<()> {
    fs::create_dir_all(data).with_context(|| format!("creating {}", data.display()))?;
    fs::create_dir_all(state).with_context(|| format!("creating {}", state.display()))?;
    let data = data
        .canonicalize()
        .with_context(|| format!("resolving {}", data.display()))?;
    let state = state
        .canonicalize()
        .with_context(|| format!("resolving {}", state.display()))?;
    if state == data || state.starts_with(&data) {
        bail!("state directory must not be the data directory or inside it");
    }
    Ok(())
}
