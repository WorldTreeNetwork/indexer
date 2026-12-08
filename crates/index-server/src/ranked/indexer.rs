//! The background indexer (design decision 9): one task, one job at a time,
//! each job pinned to one snapshot. Order on every job: validate generation →
//! open / catch up / rebuild → commit with payload (not for open) → fsync the
//! directory → manual-reload reader → warm → publish under the gate. Manifest
//! adoption only sends the new snapshot on a `watch` channel and never waits
//! on any of this.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use index_format::Entry;
use tantivy::{IndexWriter, TantivyDocument, Term};
use tokio::sync::watch;

use super::entries::{Merged, SegEntries};
use super::schema;
use super::store::{self, Generation, Payload, Relation};
use super::{RankedReader, Runtime, Stage};
use crate::app::Tasks;
use crate::state::{AppState, Snapshot};

/// Entries between checks for shutdown (and, in a rebuild, a newer snapshot).
const CHECK_EVERY: usize = 1024;

/// The generation the indexer owns and updates, and its last commit.
struct Live {
    gen: Arc<Generation>,
    payload: Payload,
    /// A reader of this exact commit is in the published edition.
    published: bool,
}

enum Outcome {
    Done,
    /// A newer snapshot arrived; run the next job for it at once.
    Superseded,
    /// Shutdown was signalled.
    Stopped,
}

struct Indexer {
    st: AppState,
    root: PathBuf,
    newest: watch::Receiver<Arc<Snapshot>>,
    stop: watch::Receiver<bool>,
    started: bool,
    live: Option<Live>,
    next_n: u64,
    /// Decision 12's bound: a rebuild was abandoned for a newer non-append
    /// snapshot and none has been published since. Set on that abandon,
    /// cleared when a rebuild is published, left as it was on failure. Not
    /// persisted: it dies with the process.
    abandoned_since_publish: bool,
}

/// What a running rebuild does about the newest adopted snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    /// The target itself, or an append of it: keep building.
    Append,
    /// Not an append of the target.
    NonAppend,
}

/// A rebuild's watch on newer snapshots: the relation is evaluated once per
/// newly seen manifest id (it hashes every segment descriptor), and the
/// verdict is reused while the newest id stays put.
struct Watch {
    target: Arc<Snapshot>,
    mine: Option<Payload>,
    seen: Option<(index_format::ManifestId, Verdict)>,
}

impl Watch {
    fn new(target: Arc<Snapshot>) -> Watch {
        Watch {
            target,
            mine: None,
            seen: None,
        }
    }

    fn verdict(&mut self, newest: &Snapshot) -> Verdict {
        let id = *newest.id();
        if id == *self.target.id() {
            return Verdict::Append;
        }
        if let Some((seen, v)) = self.seen {
            if seen == id {
                return v;
            }
        }
        let t = &self.target;
        let mine = self
            .mine
            .get_or_insert_with(|| Payload::of(t.manifest(), t.id()));
        let v = match store::relate(mine, newest.manifest(), newest.id()) {
            Relation::Paired | Relation::Ancestor(_) => Verdict::Append,
            Relation::NotUpdatable(_) => Verdict::NonAppend,
        };
        self.seen = Some((id, v));
        v
    }
}

/// Start the indexer task (no-op when search is off).
pub fn spawn(st: AppState, stop: watch::Receiver<bool>, tasks: &mut Tasks) {
    let rt = st.ranked();
    if !rt.enabled() {
        return;
    }
    let mut newest = rt.subscribe();
    let mut ix = Indexer {
        root: rt.root().to_path_buf(),
        st: st.clone(),
        newest: newest.clone(),
        stop: stop.clone(),
        started: false,
        live: None,
        next_n: 1,
        abandoned_since_publish: false,
    };
    let mut stop = stop;
    tasks.spawn(async move {
        let mut done: Option<index_format::ManifestId> = None;
        loop {
            if *stop.borrow() {
                break;
            }
            let target = newest.borrow_and_update().clone();
            if done == Some(*target.id()) {
                tokio::select! {
                    r = stop.changed() => if r.is_err() { break },
                    r = newest.changed() => if r.is_err() { break },
                }
                continue;
            }
            let t = target.clone();
            let joined = tokio::task::spawn_blocking(move || {
                let r = ix.job(t);
                (ix, r)
            })
            .await;
            let (back, r) = match joined {
                Ok(x) => x,
                Err(e) => {
                    tracing::error!(error = %e, "search indexer panicked; ranked search stays as published");
                    return Ok(());
                }
            };
            ix = back;
            match r {
                Ok(Outcome::Done) => done = Some(*target.id()),
                Ok(Outcome::Superseded) => {}
                Ok(Outcome::Stopped) => break,
                Err(e) => {
                    ix.st
                        .ranked()
                        .stats_ref()
                        .failures
                        .fetch_add(1, Ordering::SeqCst);
                    tracing::error!(error = %format!("{e:#}"), sequence = target.sequence(), "search indexing failed; retrying at the next adoption");
                    // Retry at the next adoption, with a rebuild: the owned
                    // generation's state is no longer trusted.
                    if let Some(l) = ix.live.take() {
                        if !ix.is_published_generation(&l.gen) {
                            l.gen.retire();
                        }
                    }
                    done = Some(*target.id());
                }
            }
        }
        Ok(())
    });
}

impl Indexer {
    fn rt(&self) -> &Runtime {
        self.st.ranked()
    }

    fn stopping(&self) -> bool {
        *self.stop.borrow()
    }

    fn newest_id(&self) -> index_format::ManifestId {
        *self.newest.borrow().id()
    }

    fn writer(&self, g: &Generation) -> Result<IndexWriter<TantivyDocument>> {
        let c = &self.rt().cfg;
        g.index()
            .writer_with_num_threads(c.index_threads, c.writer_heap_bytes)
            .map_err(|e| anyhow!("opening index writer: {e}"))
    }

    fn job(&mut self, target: Arc<Snapshot>) -> Result<Outcome> {
        if !self.started {
            self.startup(&target)?;
            self.started = true;
            self.rt().hook(Stage::Startup);
        }
        let rel = match &self.live {
            Some(l) => store::relate(&l.payload, target.manifest(), target.id()),
            None => Relation::NotUpdatable("no usable generation".into()),
        };
        match rel {
            Relation::Paired => {
                let l = self.live.as_ref().expect("paired implies live");
                if !l.published {
                    let r = Arc::new(RankedReader::open(l.gen.clone(), l.payload.clone())?);
                    r.warm()?;
                    self.rt().hook(Stage::BeforePublish {
                        sequence: r.sequence(),
                    });
                    let ok = self.st.publish_ranked(r);
                    self.live.as_mut().expect("live").published = ok;
                    if ok {
                        self.rt().stats_ref().opens.fetch_add(1, Ordering::SeqCst);
                        tracing::info!(
                            sequence = target.sequence(),
                            "ranked search ready (reused index)"
                        );
                    }
                }
                Ok(Outcome::Done)
            }
            Relation::Ancestor(seqs) => self.catch_up(target, seqs),
            Relation::NotUpdatable(why) => {
                tracing::info!(reason = %why, sequence = target.sequence(), "rebuilding search index");
                self.rebuild(target)
            }
        }
    }

    /// First job: choose the newest update-eligible generation and delete
    /// every other one (nothing uses them yet). A generation without a
    /// payload commit is incomplete; one that cannot be opened is corrupt.
    fn startup(&mut self, target: &Snapshot) -> Result<()> {
        std::fs::create_dir_all(&self.root)
            .with_context(|| format!("creating {}", self.root.display()))?;
        let gens = store::list_generations(&self.root)?;
        self.next_n = gens.first().map_or(1, |g| g.0 + 1);
        let threads = self.rt().cfg.search_threads;
        for (n, dir) in gens {
            if self.live.is_none() {
                match self.validate(n, dir.clone(), threads, target) {
                    Ok(l) => {
                        tracing::info!(
                            generation = n,
                            sequence = l.payload.sequence,
                            "search generation kept"
                        );
                        self.live = Some(l);
                        continue;
                    }
                    Err(e) => {
                        tracing::info!(generation = n, reason = %format!("{e:#}"), "search generation not usable; deleting")
                    }
                }
            }
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                tracing::warn!(dir = %dir.display(), error = %e, "deleting search generation failed");
            }
        }
        if let Some(l) = &self.live {
            store::sync_dir(l.gen.dir()).ok();
        }
        store::sync_dir(&self.root)?;
        Ok(())
    }

    fn validate(&self, n: u64, dir: PathBuf, threads: usize, target: &Snapshot) -> Result<Live> {
        let g = Generation::open(n, dir, threads)?;
        let p = store::read_payload(g.index()).ok_or_else(|| anyhow!("no commit payload"))?;
        if let Relation::NotUpdatable(why) = store::relate(&p, target.manifest(), target.id()) {
            return Err(anyhow!("{why}"));
        }
        // Open every segment now: truncated or missing files fail here.
        let g = Arc::new(g);
        drop(RankedReader::open(g.clone(), p.clone())?);
        Ok(Live {
            gen: g,
            payload: p,
            published: false,
        })
    }

    /// Commit with the payload of `target`, then make it durable.
    fn commit(
        &self,
        g: &Generation,
        mut w: IndexWriter<TantivyDocument>,
        payload: &Payload,
    ) -> Result<()> {
        let mut pc = w
            .prepare_commit()
            .map_err(|e| anyhow!("prepare commit: {e}"))?;
        pc.set_payload(&payload.to_json());
        pc.commit().map_err(|e| anyhow!("commit: {e}"))?;
        self.rt().hook(Stage::Committed { n: g.n() });
        // Tantivy renames meta.json without syncing the directory.
        store::sync_dir(g.dir())?;
        w.wait_merging_threads()
            .map_err(|e| anyhow!("waiting for merges: {e}"))?;
        // Merges rewrite meta.json (keeping the payload); make that durable too.
        store::sync_dir(g.dir())?;
        Ok(())
    }

    fn is_published_generation(&self, g: &Arc<Generation>) -> bool {
        self.st
            .edition()
            .ranked
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(r.generation(), g))
    }

    /// Build, warm and publish a reader of `gen`'s last commit. On success
    /// `gen` becomes the owned generation and a different previous one is
    /// retired. A refused new generation is retired (discarded).
    fn publish(&mut self, gen: Arc<Generation>, payload: Payload) -> Result<bool> {
        let r = Arc::new(RankedReader::open(gen.clone(), payload.clone())?);
        r.warm()?;
        self.rt().hook(Stage::BeforePublish {
            sequence: r.sequence(),
        });
        let ok = self.st.publish_ranked(r);
        let same = self
            .live
            .as_ref()
            .is_some_and(|l| Arc::ptr_eq(&l.gen, &gen));
        if ok || same {
            let old = self.live.replace(Live {
                gen: gen.clone(),
                payload: payload.clone(),
                published: ok,
            });
            if let Some(old) = old {
                if !Arc::ptr_eq(&old.gen, &gen) {
                    old.gen.retire();
                }
            }
        } else {
            gen.retire();
        }
        if ok {
            tracing::info!(
                sequence = payload.sequence,
                generation = gen.n(),
                "ranked search published"
            );
        } else {
            tracing::warn!(
                sequence = payload.sequence,
                "ranked reader not published (gate refused)"
            );
        }
        Ok(ok)
    }

    /// In place: for each new segment in seq order, delete each entry's id
    /// and add its document when live. Retarget while newer snapshots only
    /// append; otherwise roll back every uncommitted operation.
    fn catch_up(&mut self, target: Arc<Snapshot>, seqs: Vec<u64>) -> Result<Outcome> {
        let l = self.live.as_ref().expect("ancestor implies live");
        let gen = l.gen.clone();
        let fields = schema::fields(gen.index())?;
        let w = self.writer(&gen)?;
        let mut target = target;
        let mut pending: VecDeque<u64> = seqs.into();
        while let Some(seq) = pending.pop_front() {
            let desc = target
                .manifest()
                .segments
                .iter()
                .find(|s| s.seq == seq)
                .ok_or_else(|| anyhow!("segment {seq} not in target"))?;
            let mut it = SegEntries::new(&target, desc);
            let mut k = 0usize;
            while let Some(e) = it.next_entry()? {
                w.delete_term(Term::from_field_text(fields.id, e.identifier()));
                if let Entry::Live(r) = &e {
                    w.add_document(schema::document(&fields, r, seq))?;
                }
                k += 1;
                if k.is_multiple_of(CHECK_EVERY) && self.stopping() {
                    return self.roll_back(w, Outcome::Stopped);
                }
            }
            self.rt().hook(Stage::CatchUpApplied { seq });
            if self.stopping() {
                return self.roll_back(w, Outcome::Stopped);
            }
            // Segment boundary: follow a newer snapshot while it only appends.
            if self.newest_id() != *target.id() {
                let newest = self.newest.borrow().clone();
                let mine = Payload::of(target.manifest(), target.id());
                match store::relate(&mine, newest.manifest(), newest.id()) {
                    Relation::Ancestor(more) => {
                        tracing::info!(
                            from = target.sequence(),
                            to = newest.sequence(),
                            "search catch-up retargeted"
                        );
                        pending.extend(more);
                        target = newest;
                    }
                    _ => {
                        tracing::info!(
                            sequence = newest.sequence(),
                            "search catch-up superseded by a non-append manifest"
                        );
                        return self.roll_back(w, Outcome::Superseded);
                    }
                }
            }
        }
        let payload = Payload::of(target.manifest(), target.id());
        self.commit(&gen, w, &payload)?;
        self.rt()
            .stats_ref()
            .catchups
            .fetch_add(1, Ordering::SeqCst);
        // The new commit is not yet published; never reuse the old flag.
        if let Some(l) = self.live.as_mut() {
            l.payload = payload.clone();
            l.published = false;
        }
        self.publish(gen, payload)?;
        Ok(Outcome::Done)
    }

    fn roll_back(&self, mut w: IndexWriter<TantivyDocument>, o: Outcome) -> Result<Outcome> {
        w.rollback().map_err(|e| anyhow!("rollback: {e}"))?;
        w.wait_merging_threads()
            .map_err(|e| anyhow!("waiting for merges: {e}"))?;
        self.rt()
            .stats_ref()
            .rollbacks
            .fetch_add(1, Ordering::SeqCst);
        Ok(o)
    }

    /// Full rebuild into a new generation from the newest-wins merge of
    /// `target`, committed once at the end. The previous reader keeps
    /// answering. Superseded, stopped or failed: the unpublished directory
    /// is deleted (nothing else can hold it).
    fn rebuild(&mut self, target: Arc<Snapshot>) -> Result<Outcome> {
        let n = self.next_n;
        self.next_n += 1;
        let dir = store::gen_dir(&self.root, n);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).ok();
        }
        let gen = Arc::new(Generation::create(n, dir, self.rt().cfg.search_threads)?);
        let r = self.rebuild_into(&gen, target);
        if !matches!(r, Ok(Outcome::Done)) {
            gen.retire();
        }
        r
    }

    fn rebuild_into(&mut self, gen: &Arc<Generation>, target: Arc<Snapshot>) -> Result<Outcome> {
        let n = gen.n();
        self.rt().hook(Stage::RebuildStarted { n });
        let fields = schema::fields(gen.index())?;
        let w = self.writer(gen)?;
        let mut merged = Merged::new(&target)?;
        let mut watch = Watch::new(target.clone());
        let mut k = 0usize;
        while let Some((r, seq)) = merged.next_record()? {
            w.add_document(schema::document(&fields, &r, seq))?;
            k += 1;
            if k.is_multiple_of(CHECK_EVERY) {
                if self.stopping() {
                    return self.abandon(w, Outcome::Stopped);
                }
                if self.superseded(&mut watch) {
                    return self.abandon(w, Outcome::Superseded);
                }
            }
        }
        self.rt().hook(Stage::RebuildAdded { n });
        if self.stopping() {
            return self.abandon(w, Outcome::Stopped);
        }
        if self.superseded(&mut watch) {
            return self.abandon(w, Outcome::Superseded);
        }
        let payload = Payload::of(target.manifest(), target.id());
        self.commit(gen, w, &payload)?;
        store::sync_dir(&self.root)?;
        self.rt()
            .stats_ref()
            .rebuilds
            .fetch_add(1, Ordering::SeqCst);
        tracing::info!(
            generation = n,
            docs = k,
            sequence = target.sequence(),
            "search index rebuilt"
        );
        if self.publish(gen.clone(), payload)? {
            self.abandoned_since_publish = false;
        }
        Ok(Outcome::Done)
    }

    /// Decision 12: does the newest adopted snapshot abandon this rebuild?
    /// An append of the target never does (the published index is then one
    /// catch-up behind). Anything else does, unless a rebuild was already
    /// abandoned since the last published one; that abandon sets the bound.
    fn superseded(&mut self, watch: &mut Watch) -> bool {
        let newest = self.newest.borrow().clone();
        match watch.verdict(&newest) {
            Verdict::Append => false,
            Verdict::NonAppend if self.abandoned_since_publish => false,
            Verdict::NonAppend => {
                tracing::info!(
                    from = watch.target.sequence(),
                    to = newest.sequence(),
                    "search rebuild abandoned for a non-append manifest"
                );
                self.abandoned_since_publish = true;
                true
            }
        }
    }

    fn abandon(&self, w: IndexWriter<TantivyDocument>, o: Outcome) -> Result<Outcome> {
        // The writer and its threads end before the directory is deleted
        // (the generation is retired and dropped by the caller's return).
        drop(w);
        self.rt()
            .stats_ref()
            .abandoned
            .fetch_add(1, Ordering::SeqCst);
        Ok(o)
    }
}
