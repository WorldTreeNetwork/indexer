use super::*;
use anyhow::Context;
use std::{
    fs::{self, File, OpenOptions},
    sync::atomic::Ordering,
    time::Duration,
};
#[derive(Default)]
pub(crate) struct Work {
    pub scanned: bool,
    pub last_finished: Option<u64>,
    pub retained: Vec<Arc<Reader>>,
}
/// Head bytes plus the snapshot file's identity. Snapshots are immutable and named by sweep, so an
/// unchanged stamp means the bytes verified earlier are the bytes on disk now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    head: Vec<u8>,
    file: (u64, u64, u64, i64, i64),
}
fn stamp(rt: &Runtime) -> Result<Stamp> {
    use std::{io::Read, os::unix::fs::MetadataExt};
    let dir = rt.cfg.source.as_ref().context("library disabled")?;
    let mut head = Vec::new();
    File::open(dir.join("library.json"))?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut head)?;
    let parsed: library_format::Head = serde_json::from_slice(&head)?;
    if parsed.file.contains('/') || parsed.file.contains("..") {
        anyhow::bail!("unsafe library head");
    }
    let m = fs::metadata(dir.join("snapshots").join(&parsed.file))?;
    Ok(Stamp {
        head,
        file: (m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()),
    })
}
fn status(rt: &Runtime) -> Result<library_format::Reader> {
    let result = library_format::Reader::open(rt.cfg.source.as_ref().context("library disabled")?);
    let mut s = rt.source.lock().unwrap_or_else(|e| e.into_inner());
    match &result {
        Ok(r) => {
            if let Some(old) = &s.head {
                if old.lineage == r.head.lineage
                    && old.generation == r.head.generation
                    && (s.conflict || old.sha256 != r.head.sha256 || old.sweep != r.head.sweep)
                {
                    s.conflict = true;
                    s.failed = true;
                    anyhow::bail!("library source equal-generation identity conflict");
                }
            }
            s.head = Some(r.head.clone());
            s.failed = false;
            s.conflict = false;
        }
        Err(_) => {
            s.failed = true;
            s.verified = None;
        }
    };
    result
}
/// One blocking refresh. Serializes across ticks/processes. A static current target is a no-op.
pub fn tick(
    state: &crate::AppState,
    at: u64,
    mut hook: impl FnMut(Stage) -> Result<()>,
) -> Result<bool> {
    let rt = state.library();
    if !rt.enabled() {
        return Ok(false);
    }
    let mut work = rt.work.lock().unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(&rt.root)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(rt.root.join("writer.lock"))?;
    lock.try_lock().context("library index writer locked")?;
    // Lag origin captured before pinning either input. Never overwritten by stamp/restart.
    let started = at;
    let snapshot = state.current();
    // Full verification reads and hashes the whole snapshot. Do it when the source changes or a
    // build needs the rows, not on every idle tick.
    let seen = stamp(rt).ok();
    let cached = {
        let s = rt.source.lock().unwrap_or_else(|e| e.into_inner());
        if seen.is_some() && s.verified == seen && !s.failed && !s.conflict {
            s.head.clone()
        } else {
            None
        }
    };
    let (head, mut opened) = match cached {
        Some(head) => (head, None),
        None => {
            let reader = status(rt)?;
            rt.source.lock().unwrap_or_else(|e| e.into_inner()).verified = seen;
            (reader.head.clone(), Some(reader))
        }
    };
    if !work.scanned {
        for e in fs::read_dir(&rt.root)? {
            let e = e?;
            let generation_path = e.path();
            if !e.file_name().to_string_lossy().starts_with("g-") {
                continue;
            }
            match store::open(rt, &e.path()) {
                Ok(r) => {
                    if r.payload.source.lineage == head.lineage
                        && r.payload.source.generation == head.generation
                        && (r.payload.source.sha256 != head.sha256
                            || r.payload.source.sweep != head.sweep)
                    {
                        let mut s = rt.source.lock().unwrap_or_else(|e| e.into_inner());
                        s.conflict = true;
                        s.failed = true;
                        anyhow::bail!("library source conflicts with retained generation");
                    }
                    work.retained.push(r)
                }
                Err(e) => {
                    tracing::warn!(error=%e,"ignoring incomplete/corrupt library generation");
                    let _ = fs::remove_dir_all(&generation_path);
                }
            }
        }
        work.scanned = true;
    }
    work.retained.sort_by(|a, b| {
        b.payload
            .source
            .generation
            .cmp(&a.payload.source.generation)
            .then(b.payload.started.cmp(&a.payload.started))
    });
    for r in &work.retained {
        if r.acquire_at(&snapshot, at).is_ok() && r.payload.settings == effective(rt, &head) {
            state.publish_library(r.clone());
            break;
        }
    }
    prune(&mut work, state);
    let current = state.edition();
    if let Some(r) = &current.library {
        if r.payload.catalogue.manifest_id == snapshot.id_hex()
            && r.payload.source == head
            && r.payload.settings == effective(rt, &head)
        {
            return Ok(false);
        }
    }
    if work
        .last_finished
        .is_some_and(|last| at.saturating_sub(last) < rt.cfg.settings.rebuild_secs)
    {
        return Ok(false);
    }
    work.last_finished = Some(at);
    let source = match opened.take() {
        Some(reader) => reader,
        None => status(rt)?,
    };
    let r = store::build(rt, &snapshot, source, started, |stage| {
        if stage == Stage::Batch || stage == Stage::Started {
            hook(stage)?;
            while state.ranked().rebuilding.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
                hook(stage)?;
            }
        }
        hook(stage)
    })?;
    work.last_finished = Some(at);
    // Full validation outside edition gate. State publication rechecks cached identity + latest snapshot under it.
    hook(Stage::BeforePublish)?;
    let head = status(rt)?.head;
    if !store::source_compatible(&r.payload, &head) {
        bail!("library source changed incompatibly during build");
    }
    let published = state.publish_library(r.clone());
    work.retained.push(r);
    work.retained.sort_by(|a, b| {
        b.payload.started.cmp(&a.payload.started).then(
            b.payload
                .source
                .generation
                .cmp(&a.payload.source.generation),
        )
    });
    prune(&mut work, state);
    File::open(&rt.root)?.sync_all()?;
    Ok(published)
}
fn prune(work: &mut Work, state: &crate::AppState) {
    let active = state.edition().library.clone();
    let mut slots = if active.is_some() { 1 } else { 2 };
    work.retained.retain(|r| {
        if active.as_ref().is_some_and(|a| Arc::ptr_eq(a, r)) {
            return true;
        }
        if slots > 0 {
            slots -= 1;
            return true;
        }
        if Arc::strong_count(r) > 1 {
            return true;
        }
        let _ = fs::remove_dir_all(&r.dir);
        false
    });
}
fn effective(rt: &Runtime, h: &library_format::Head) -> Settings {
    let mut s = rt.cfg.settings.clone();
    s.description &= h.projection == "prose";
    s
}
pub fn spawn(
    state: crate::AppState,
    mut stop: tokio::sync::watch::Receiver<bool>,
    tasks: &mut crate::app::Tasks,
) {
    if !state.library().enabled() {
        return;
    }
    tasks.spawn(async move{
 loop{
 if *stop.borrow(){return Ok(());}
 let st=state.clone();let cancelled=stop.clone();let result=tokio::task::spawn_blocking(move||tick(&st,now(),|_|{if *cancelled.borrow(){anyhow::bail!("library worker stopping");}Ok(())})).await?;
 if let Err(e)=result{tracing::warn!(error=%format!("{e:#}"),"library refresh failed");}
 tokio::select!{_=tokio::time::sleep(Duration::from_secs(1))=>{},_=stop.changed()=>{if *stop.borrow(){return Ok(());}}}
 }
 });
}
