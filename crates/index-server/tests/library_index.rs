use index_format::{Entry, Record};
use index_server::{
    library::{self, Stage},
    testing::{synthetic_records, test_key, Fixture},
    AppState, Config, ReloadOutcome,
};
use library_format::{Counters, Field, Head, Row, SnapshotWriter, VERSION};
use serde_json::json;
use std::{
    fs::{self, File},
    path::Path,
    sync::Arc,
};
use tantivy::{
    collector::{Count, TopDocs},
    query::{AllQuery, PhraseQuery, TermQuery},
    schema::IndexRecordOption,
    Term,
};
fn source(
    dir: &Path,
    records: &[Record],
    generation: u64,
    creator: Option<&str>,
    prose: bool,
) -> Head {
    fs::create_dir_all(dir.join("snapshots")).unwrap();
    let sweep = format!("{generation:032x}");
    // This suite builds from the compressed form the crawler writes; the other library suites
    // keep uncompressed version 1 fixtures, which the reader must still accept.
    let file = library_format::snapshot_name(VERSION, &sweep).unwrap();
    let mut w =
        SnapshotWriter::compressed(File::create(dir.join("snapshots").join(&file)).unwrap())
            .unwrap();
    for r in records {
        w.push(&Row {
            identifier: r.identifier.clone(),
            btih: r.infohash,
            source_updated: Field::default(),
            creator: Field::source(creator.map(|s| json!(s)).as_ref(), true),
            subject: Field::source(Some(&json!(["space", "science"])), true),
            date: Field::source(Some(&json!("1979-01-01")), true),
            language: Field::source(Some(&json!(["English", "unknown"])), true),
            description: Field::description(Some(&json!("<p>owls dusk</p>")), prose),
        })
        .unwrap();
    }
    let (rows, bytes, sha256) = w.finish().unwrap();
    let h = Head {
        version: VERSION,
        lineage: "abc".into(),
        sweep,
        generation,
        query: "*:*".into(),
        projection: if prose { "prose" } else { "short" }.into(),
        file,
        rows,
        bytes,
        sha256,
        counters: Counters::default(),
    };
    head(dir, &h);
    h
}
fn head(dir: &Path, h: &Head) {
    fs::write(dir.join("library.json"), serde_json::to_vec(h).unwrap()).unwrap();
}
fn setup(dir: &Path, records: Vec<Record>) -> (Fixture, Config) {
    let f = Fixture::create(
        dir.join("data"),
        test_key(9),
        16384,
        100,
        records.into_iter().map(Entry::Live).collect(),
    )
    .unwrap();
    let mut c = Config::new(&f.dir, f.public_key());
    c.search.enabled = false;
    c.library.source = Some(dir.join("source"));
    c.library.settings.max_bytes = 100_000_000;
    c.library.settings.max_lag_secs = 600;
    c.library.settings.rebuild_secs = 1;
    (f, c)
}
fn tick(st: &AppState, at: u64) -> bool {
    library::tick(st, at, |_| Ok(())).unwrap()
}
fn reader(st: &AppState) -> Arc<library::Reader> {
    st.edition().library.clone().unwrap()
}
fn term_count(st: &AppState, field: tantivy::schema::Field, term: &str) -> usize {
    let e = st.edition();
    let r = e.library.as_ref().unwrap();
    let q = r.acquire(&e.snapshot).unwrap();
    q.searcher()
        .search(
            &TermQuery::new(Term::from_field_text(field, term), IndexRecordOption::Basic),
            &Count,
        )
        .unwrap()
}
#[test]
fn combined_join_filters_evidence_and_description_switch() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(3);
    let (_f, mut c) = setup(d.path(), records.clone());
    let mut metadata = vec![records[0].clone(), records[1].clone()];
    metadata[1].infohash = [0; 20];
    let mut orphan = records[2].clone();
    orphan.identifier = "z-orphan".into();
    metadata.push(orphan);
    source(
        c.library.source.as_ref().unwrap(),
        &metadata,
        1,
        Some("Douglas Adams"),
        true,
    );
    c.library.settings.description = true;
    let st = AppState::from_config(&c).unwrap();
    assert!(tick(&st, library::now() - 30));
    let r = reader(&st);
    assert_eq!(
        (
            r.payload().counts.documents,
            r.payload().counts.bound,
            r.payload().counts.mismatch,
            r.payload().counts.absent,
            r.payload().counts.orphans
        ),
        (3, 1, 1, 1, 1)
    );
    let snap = st.current();
    let q = r.acquire(&snap).unwrap();
    let filter = library::filter(q.fields(), None, Some((1979, 1979)), &["en".into()]);
    assert_eq!(library::count(&q, filter.as_ref()).unwrap(), 1);
    assert_eq!(term_count(&st, q.fields().description, "owl"), 1);
    let hits = q
        .searcher()
        .search(&AllQuery, &TopDocs::with_limit(3).order_by_score())
        .unwrap();
    let hit = hits
        .iter()
        .map(|(_, a)| q.hit(*a).unwrap())
        .find(|h| h.identifier == records[0].identifier)
        .unwrap();
    assert!(hit.binds(&records[0]));
    assert_eq!(hit.evidence.creators, vec!["Douglas Adams"]);
    assert_eq!(hit.evidence.language_raw, vec!["English", "unknown"]);
    let addr = hits
        .iter()
        .find(|(_, a)| q.hit(*a).unwrap().identifier == records[0].identifier)
        .unwrap()
        .1;
    let terms = q.analyze("Adams owls");
    let matches = q.matched_fields(addr, &terms).unwrap();
    assert!(matches
        .iter()
        .any(|(_, f)| f.contains(&"description".into())));
}
#[test]
fn metadata_replacement_static_target_and_source_rollback_reuse() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(2);
    let (_f, c) = setup(d.path(), records.clone());
    let dir = c.library.source.as_ref().unwrap();
    let first = source(dir, &records, 1, Some("Old"), true);
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 100;
    assert!(tick(&st, at));
    let original = reader(&st);
    assert!(!tick(&st, at + 1));
    source(dir, &records, 2, None, true);
    assert!(tick(&st, at + 2));
    let next = reader(&st);
    assert_ne!(original.generation(), next.generation());
    let q = next.acquire(&st.current()).unwrap();
    assert_eq!(term_count(&st, q.fields().creator, "old"), 0);
    head(dir, &first);
    assert!(!tick(&st, at + 3));
    assert_eq!(reader(&st).generation(), original.generation());
}
#[test]
fn lag_is_enforced_on_acquisition_and_survives_restart() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(1);
    let (mut f, mut c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, false);
    c.library.settings.max_lag_secs = 10;
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 100;
    assert!(tick(&st, at));
    let r = reader(&st);
    assert!(r.acquire(&st.current()).is_ok());
    f.append_delta(vec![Entry::Live(synthetic_records(2)[1].clone())])
        .unwrap();
    assert!(matches!(
        st.reload_blocking(),
        ReloadOutcome::Adopted { .. }
    ));
    assert!(r.acquire(&st.current()).is_err());
    let restarted = AppState::from_config(&c).unwrap();
    assert!(restarted.edition().library.is_none());
    let _ = library::tick(&restarted, library::now(), |s| {
        if s == Stage::Started {
            anyhow::bail!("stop")
        } else {
            Ok(())
        }
    });
    assert!(restarted.edition().library.is_none());
    assert_eq!(r.payload().started, at);
}
#[test]
fn crash_recovery_verified_stamp_and_startup_requires_source() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(2);
    let (_f, c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, true);
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 20;
    assert!(library::tick(&st, at, |s| if s == Stage::Unverified {
        anyhow::bail!("crash")
    } else {
        Ok(())
    })
    .is_err());
    assert!(st.edition().library.is_none());
    assert!(library::tick(&st, at + 1, |s| if s == Stage::Verified {
        anyhow::bail!("post-stamp crash")
    } else {
        Ok(())
    })
    .is_err());
    assert!(st.edition().library.is_none());
    let restarted = AppState::from_config(&c).unwrap();
    assert!(!tick(&restarted, at + 2));
    assert_eq!(reader(&restarted).payload().counts.documents, 2);
    fs::write(
        c.library.source.as_ref().unwrap().join("library.json"),
        b"broken",
    )
    .unwrap();
    let bad = AppState::from_config(&c).unwrap();
    assert!(library::tick(&bad, at + 3, |_| Ok(())).is_err());
    assert!(bad.edition().library.is_none());
}
#[test]
fn byte_refusal_preserves_current_and_short_projection_omits_prose() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(1);
    let (_f, mut c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, false);
    c.library.settings.description = true;
    c.library.settings.max_bytes = 1;
    let bad = AppState::from_config(&c).unwrap();
    assert!(library::tick(&bad, library::now(), |_| Ok(())).is_err());
    assert!(bad.edition().library.is_none());
    c.library.settings.max_bytes = 100_000_000;
    let st = AppState::from_config(&c).unwrap();
    tick(&st, library::now());
    let r = reader(&st);
    assert!(!r.payload().settings.description);
    let q = r.acquire(&st.current()).unwrap();
    assert_eq!(term_count(&st, q.fields().description, "owl"), 0);
}
#[test]
fn catalogue_append_coalesces_and_rollup_withdraws() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(2);
    let (mut f, c) = setup(d.path(), vec![records[0].clone()]);
    source(c.library.source.as_ref().unwrap(), &records, 1, None, false);
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 40;
    let mut appended = false;
    assert!(library::tick(&st, at, |s| {
        if s == Stage::Unverified && !appended {
            f.append_delta(vec![Entry::Live(records[1].clone())])?;
            st.reload_blocking();
            appended = true;
        }
        Ok(())
    })
    .unwrap());
    assert_eq!(reader(&st).sequence(), 1);
    assert!(tick(&st, at + 2));
    assert_eq!(reader(&st).sequence(), 2);
    assert!(!tick(&st, at + 4));
    let new = index_server::testing::write_segments(
        &f.dir,
        f.cfg,
        f.next_seq(),
        records.into_iter().map(Entry::Live).collect(),
    )
    .unwrap();
    let (s, m) = f.successor(new).unwrap();
    index_server::store::install_manifest(&f.dir, &s, &f.public_key()).unwrap();
    f.adopt(s, m);
    st.reload_blocking();
    assert!(st.edition().library.is_none());
    assert!(tick(&st, at + 6));
    assert_eq!(reader(&st).sequence(), 3);
}
#[test]
fn creator_boundaries_plain_title_and_description_off() {
    let d = tempfile::tempdir().unwrap();
    let mut records = synthetic_records(1);
    records[0].title = "Running".into();
    let (_f, c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, true);
    // Rewrite source row with two independent creator values.
    let path = c.library.source.as_ref().unwrap();
    let mut r = library_format::Reader::open(path)
        .unwrap()
        .next_row()
        .unwrap()
        .unwrap();
    r.creator = Field::source(Some(&json!(["Alice Smith", "Bob Jones"])), true);
    let mut w = SnapshotWriter::compressed(
        File::create(path.join("snapshots/00000000000000000000000000000001.jsonl.zst")).unwrap(),
    )
    .unwrap();
    w.push(&r).unwrap();
    let (n, b, h) = w.finish().unwrap();
    let mut hd: Head =
        serde_json::from_slice(&fs::read(path.join("library.json")).unwrap()).unwrap();
    hd.rows = n;
    hd.bytes = b;
    hd.sha256 = h;
    head(path, &hd);
    let st = AppState::from_config(&c).unwrap();
    tick(&st, library::now());
    let reader = reader(&st);
    let snap = st.current();
    let q = reader.acquire(&snap).unwrap();
    assert_eq!(term_count(&st, q.fields().title, "run"), 1);
    assert_eq!(term_count(&st, q.fields().title_plain, "running"), 1);
    assert_eq!(term_count(&st, q.fields().description, "owl"), 0);
    let mut phrase = PhraseQuery::new(vec![
        Term::from_field_text(q.fields().creator, "smith"),
        Term::from_field_text(q.fields().creator, "bob"),
    ]);
    phrase.set_slop(10);
    assert_eq!(q.searcher().search(&phrase, &Count).unwrap(), 0);
}
#[test]
fn unconfigured_defaults_and_required_bounds() {
    let d = tempfile::tempdir().unwrap();
    let (f, mut c) = setup(d.path(), synthetic_records(1));
    c.library = Default::default();
    let st = AppState::from_config(&c).unwrap();
    assert!(!tick(&st, library::now()));
    assert!(!f.dir.join("library-index").exists());
    assert!(st.edition().library.is_none());
    c.library.source = Some(d.path().join("source"));
    assert!(AppState::from_config(&c).is_err());
}
#[test]
fn deletion_and_source_lineage_rollback_rebuild_branch() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(2);
    let (mut f, c) = setup(d.path(), records.clone());
    let dir = c.library.source.as_ref().unwrap();
    let original = source(dir, &records, 1, Some("old"), true);
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 80;
    tick(&st, at);
    let token = reader(&st).generation().to_owned();
    f.append_delta(vec![Entry::Tombstone(records[0].identifier.clone())])
        .unwrap();
    st.reload_blocking();
    tick(&st, at + 2);
    assert_eq!(reader(&st).payload().counts.documents, 1);
    let mut replaced = source(dir, &records, 2, Some("new"), true);
    replaced.lineage = "replacement".into();
    head(dir, &replaced);
    tick(&st, at + 4);
    assert_eq!(reader(&st).payload().source.lineage, "replacement");
    // Original catalogue lineage proof no longer holds after a full base replacement.
    let segs = index_server::testing::write_segments(
        &f.dir,
        f.cfg,
        f.next_seq(),
        vec![Entry::Live(records[1].clone())],
    )
    .unwrap();
    let (s, m) = f.successor(segs).unwrap();
    index_server::store::install_manifest(&f.dir, &s, &f.public_key()).unwrap();
    f.adopt(s, m);
    st.reload_blocking();
    head(dir, &original);
    tick(&st, at + 6);
    let rebuilt = reader(&st);
    assert_ne!(rebuilt.generation(), token);
    assert_eq!(rebuilt.payload().counts.documents, 1);
    assert_eq!(rebuilt.payload().source.lineage, original.lineage);
}
#[test]
fn equal_source_generation_conflict_withdraws_and_is_not_built() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(1);
    let (_f, c) = setup(d.path(), records.clone());
    let dir = c.library.source.as_ref().unwrap();
    source(dir, &records, 1, Some("old"), true);
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 20;
    tick(&st, at);
    let r = reader(&st);
    source(dir, &records, 1, Some("conflict"), true);
    assert!(library::tick(&st, at + 2, |_| Ok(())).is_err());
    assert!(r.acquire(&st.current()).is_err());
    assert!(library::tick(&st, at + 3, |_| Ok(())).is_err());
    source(dir, &records, 2, Some("resolved"), true);
    assert!(tick(&st, at + 4));
}
#[test]
fn source_failure_expires_pinned_reader_without_reload() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(1);
    let (_f, mut c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, false);
    c.library.settings.max_lag_secs = 10;
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 20;
    tick(&st, at);
    let r = reader(&st);
    fs::write(
        c.library.source.as_ref().unwrap().join("library.json"),
        "broken",
    )
    .unwrap();
    assert!(library::tick(&st, at + 1, |_| Ok(())).is_err());
    assert!(r.acquire(&st.current()).is_err());
    assert!(r.acquire(&st.current()).is_err());
}
#[test]
fn rollup_during_build_cannot_publish_unproven_history() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(1);
    let (mut f, c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, false);
    let st = AppState::from_config(&c).unwrap();
    let at = library::now() - 20;
    let mut rolled = false;
    assert!(!library::tick(&st, at, |s| {
        if s == Stage::Unverified && !rolled {
            let segs = index_server::testing::write_segments(
                &f.dir,
                f.cfg,
                f.next_seq(),
                records.clone().into_iter().map(Entry::Live).collect(),
            )?;
            let (s, m) = f.successor(segs)?;
            index_server::store::install_manifest(&f.dir, &s, &f.public_key())?;
            f.adopt(s, m);
            st.reload_blocking();
            rolled = true;
        }
        Ok(())
    })
    .unwrap());
    assert!(st.edition().library.is_none());
    assert!(tick(&st, at + 2));
}
#[test]
fn equal_sequence_different_manifest_and_foreign_publisher_refuse() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(1);
    let (mut f, c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, false);
    let st = AppState::from_config(&c).unwrap();
    tick(&st, library::now());
    let r = reader(&st);
    f.manifest.created_unix += 1;
    let changed = f.manifest.sign(&f.key).unwrap();
    fs::write(
        index_server::store::manifest_path(&f.dir),
        changed.to_bytes(),
    )
    .unwrap();
    let other = AppState::from_config(&c).unwrap();
    assert!(!r.compatible(&other.current()));
    let foreign = Fixture::create(
        d.path().join("foreign"),
        test_key(42),
        16384,
        100,
        records.into_iter().map(Entry::Live).collect(),
    )
    .unwrap();
    let foreign_state = AppState::open(&foreign.dir, foreign.public_key(), 8).unwrap();
    assert!(!r.compatible(&foreign_state.current()));
}
#[tokio::test]
async fn configured_background_worker_publishes_and_stops() {
    let d = tempfile::tempdir().unwrap();
    let records = synthetic_records(1);
    let (_f, c) = setup(d.path(), records.clone());
    source(c.library.source.as_ref().unwrap(), &records, 1, None, false);
    let server = index_server::start(c).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while server.state().edition().library.is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let r = reader(server.state());
    assert!(r.acquire(&server.state().current()).is_ok());
    server.shutdown().await.unwrap();
}
#[test]
fn library_cli_flags_require_explicit_limits_and_parse_settings() {
    use clap::Parser;
    use index_server::cli::{Cli, Cmd};
    fn config(extra: &[&str]) -> anyhow::Result<Config> {
        let key = test_key(9)
            .verifying_key()
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let mut args = vec![
            "index-server",
            "serve",
            "--data",
            "/d",
            "--publisher-key",
            &key,
        ];
        args.extend_from_slice(extra);
        match Cli::try_parse_from(args)?.cmd {
            Cmd::Serve(a) => a.to_config(),
            _ => unreachable!(),
        }
    }
    assert!(config(&["--library", "/s"]).is_err());
    let c = config(&[
        "--library",
        "/s",
        "--library-index-max-bytes",
        "100000000",
        "--library-max-lag-secs",
        "600",
        "--library-description",
        "on",
        "--library-index-threads",
        "2",
        "--library-writer-heap",
        "64",
    ])
    .unwrap();
    assert!(c.library.settings.description);
    assert_eq!(c.library.settings.index_threads, 2);
    assert_eq!(c.library.settings.heap_bytes, 64_000_000);
}
