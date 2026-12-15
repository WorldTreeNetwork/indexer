//! External sort of checkpointed pages. Pages are already strictly ordered;
//! a run that repeats or rewinds an identifier is an error, not a reorder.

use std::fs::File;
use std::io::{BufReader, Read};

use anyhow::{bail, Context, Result};

use crate::records::{read_record, StoredRecord};
use crate::state::{self, SortPlan, RUN_MAGIC};

pub struct Merge {
    runs: Vec<RunIn>,
    heads: Vec<Option<StoredRecord>>,
}

struct RunIn {
    reader: BufReader<File>,
    left: u32,
}

impl Merge {
    pub fn open(state_dir: &std::path::Path, plan: &SortPlan) -> Result<Self> {
        let mut runs = Vec::with_capacity(plan.runs.len());
        let mut heads = Vec::with_capacity(plan.runs.len());
        for (i, _) in plan.runs.iter().enumerate() {
            let path = state::run_path(state_dir, i as u32);
            let mut run = RunIn::open(&path)?;
            heads.push(run.next_rec()?);
            runs.push(run);
        }
        Ok(Self { runs, heads })
    }

    pub fn pop(&mut self) -> Result<Option<StoredRecord>> {
        let mut best: Option<usize> = None;
        for (i, head) in self.heads.iter().enumerate() {
            let Some(rec) = head else { continue };
            match best {
                None => best = Some(i),
                Some(b) => {
                    let other = self.heads[b].as_ref().expect("best head");
                    if rec.identifier.as_bytes() < other.identifier.as_bytes() {
                        best = Some(i);
                    } else if rec.identifier == other.identifier {
                        bail!("duplicate identifier {} in sorted runs", rec.identifier);
                    }
                }
            }
        }
        let Some(i) = best else { return Ok(None) };
        let rec = self.heads[i].take().expect("chosen head");
        self.heads[i] = self.runs[i].next_rec()?;
        Ok(Some(rec))
    }
}

impl RunIn {
    fn open(path: &std::path::Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut reader = BufReader::new(file);
        let mut magic = [0u8; 4];
        reader.read_exact(&mut magic)?;
        if &magic != RUN_MAGIC {
            bail!("{} is not a sort run", path.display());
        }
        let mut ver = [0u8; 1];
        reader.read_exact(&mut ver)?;
        if ver[0] != 1 {
            bail!("{} has an unknown run version", path.display());
        }
        let mut n = [0u8; 4];
        reader.read_exact(&mut n)?;
        Ok(Self {
            reader,
            left: u32::from_le_bytes(n),
        })
    }

    fn next_rec(&mut self) -> Result<Option<StoredRecord>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        read_record(&mut self.reader)
            .context("reading a sorted record")
            .map(Some)
    }
}

pub fn ensure_sorted(state_dir: &std::path::Path, pages: u32, budget: u64) -> Result<SortPlan> {
    if let Some(plan) = state::load_plan(state_dir)? {
        if plan_matches(state_dir, &plan, pages, budget)? {
            return Ok(plan);
        }
    }
    rebuild(state_dir, pages, budget)
}

fn plan_matches(
    state_dir: &std::path::Path,
    plan: &SortPlan,
    pages: u32,
    budget: u64,
) -> Result<bool> {
    if plan.pages != pages || plan.budget != budget {
        return Ok(false);
    }
    for (i, count) in plan.runs.iter().enumerate() {
        let path = state::run_path(state_dir, i as u32);
        if !path.exists() {
            return Ok(false);
        }
        let got =
            state::read_run_count(&path).with_context(|| format!("reading {}", path.display()))?;
        if got != *count {
            return Ok(false);
        }
    }
    Ok(true)
}

fn rebuild(state_dir: &std::path::Path, pages: u32, budget: u64) -> Result<SortPlan> {
    let plan_file = state::plan_path(state_dir);
    if plan_file.exists() {
        std::fs::remove_file(&plan_file)
            .with_context(|| format!("removing {}", plan_file.display()))?;
    }
    state::clear_files(&state::runs_dir(state_dir))?;
    std::fs::create_dir_all(state::runs_dir(state_dir))?;
    let mut runs = Vec::new();
    let mut batch: Vec<StoredRecord> = Vec::new();
    let mut used = 0u64;
    for index in 0..pages {
        let path = state::page_path(state_dir, index);
        let records = state::read_page(&path)?;
        for rec in records {
            let size = rec.mem_size().max(1);
            if !batch.is_empty() && used.saturating_add(size) > budget {
                flush_run(state_dir, &mut runs, &mut batch, &mut used)?;
            }
            if let Some(prev) = batch.last() {
                if rec.identifier.as_bytes() <= prev.identifier.as_bytes() {
                    bail!(
                        "spooled records are not strictly ascending at {}",
                        rec.identifier
                    );
                }
            }
            used = used.saturating_add(size);
            batch.push(rec);
        }
    }
    if !batch.is_empty() {
        flush_run(state_dir, &mut runs, &mut batch, &mut used)?;
    }
    let plan = SortPlan {
        budget,
        pages,
        runs,
    };
    state::save_plan(state_dir, &plan)?;
    Ok(plan)
}

fn flush_run(
    state_dir: &std::path::Path,
    runs: &mut Vec<u32>,
    batch: &mut Vec<StoredRecord>,
    used: &mut u64,
) -> Result<()> {
    let index = runs.len() as u32;
    let count = u32::try_from(batch.len()).context("run longer than u32")?;
    state::write_run(&state::run_path(state_dir, index), batch).context("writing a sort run")?;
    runs.push(count);
    batch.clear();
    *used = 0;
    Ok(())
}
