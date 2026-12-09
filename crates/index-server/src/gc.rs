//! `index-server gc`: list or unlink segment files the installed manifest
//! does not name. `serve` and the crawler do not call this.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use index_format::VerifyingKey;

use crate::store::{self, Publisher};

#[derive(Args, Debug)]
pub struct GcArgs {
    /// Data directory (manifest.ixsm + segments/).
    #[arg(long)]
    pub data: PathBuf,
    /// Trusted publisher Ed25519 public key, 64 hex digits.
    #[arg(long)]
    pub publisher_key: String,
    /// Unreferenced files younger than this stay. `Nh`, `Nm`, `Ns`, or seconds.
    #[arg(long, default_value = "24h", value_parser = parse_grace)]
    pub grace: Duration,
    /// Unlink the eligible files. Without this flag the command only lists them.
    #[arg(long)]
    pub delete: bool,
}

#[derive(Debug)]
struct GraceParseError;

impl std::fmt::Display for GraceParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("expected seconds, or a number ending in s, m, or h")
    }
}

impl std::error::Error for GraceParseError {}

fn parse_grace(raw: &str) -> Result<Duration, GraceParseError> {
    let s = raw.trim();
    let (num, mult) = match s.as_bytes().last().map(u8::to_ascii_lowercase) {
        Some(b'h') => (&s[..s.len() - 1], 3600u64),
        Some(b'm') => (&s[..s.len() - 1], 60),
        Some(b's') => (&s[..s.len() - 1], 1),
        _ => (s, 1),
    };
    if num.is_empty() {
        return Err(GraceParseError);
    }
    let n: u64 = num.parse().map_err(|_| GraceParseError)?;
    Ok(Duration::from_secs(n.saturating_mul(mult)))
}

pub fn run(args: &GcArgs) -> Result<()> {
    let key = crate::cli::parse_key(&args.publisher_key)?;
    let plan = plan(&args.data, &key, args.grace, SystemTime::now(), args.delete)?;
    print!("{}", report(&plan, args.delete));
    Ok(())
}

fn report(plan: &[(PathBuf, u64)], delete: bool) -> String {
    let mut out = String::new();
    for (path, len) in plan {
        out.push_str(&format!("{len} {}\n", path.display()));
    }
    let bytes: u64 = plan.iter().map(|(_, len)| len).sum();
    let verb = if delete { "deleted" } else { "would delete" };
    out.push_str(&format!("{verb} {} files, {bytes} bytes\n", plan.len()));
    out
}

/// Eligible `(path, length)` pairs. When `delete` is set, those paths are
/// unlinked before this returns, while the publisher lock is still held.
/// The lock is what the `_publisher` binding keeps until the last unlink.
fn plan(
    data: &Path,
    key: &VerifyingKey,
    grace: Duration,
    now: SystemTime,
    delete: bool,
) -> Result<Vec<(PathBuf, u64)>> {
    // `Publisher::try_open` creates the directory and the lock file. A missing
    // path must fail before that, or a typo would leave `.publish.lock` behind.
    if !data.exists() {
        bail!("data directory {} does not exist", data.display());
    }
    let manifest = store::manifest_path(data);
    if !manifest.exists() {
        bail!("installed manifest {} is missing", manifest.display());
    }

    let _publisher = Publisher::try_open(data)?.ok_or_else(|| anyhow!("publisher lock is held"))?;
    let (_signed, manifest) =
        store::read_manifest(data, key).context("installed manifest does not verify")?;

    let referenced: HashSet<OsString> = manifest
        .segments
        .iter()
        .map(|seg| OsString::from(format!("s{:020}.seg", seg.seq)))
        .collect();

    let dir = store::segments_dir(data);
    let mut eligible = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(eligible),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let path = entry.path();
        // `lstat`: a symlink child's age is its own, and a directory stays.
        let meta =
            fs::symlink_metadata(&path).with_context(|| format!("statting {}", path.display()))?;
        let kind = meta.file_type();
        if !kind.is_file() && !kind.is_symlink() {
            continue;
        }
        if referenced.contains(&entry.file_name()) {
            continue;
        }
        let mtime = meta
            .modified()
            .with_context(|| format!("modification time of {}", path.display()))?;
        let older = match now.duration_since(mtime) {
            Ok(age) => age > grace,
            Err(_) => false,
        };
        if older {
            eligible.push((path, meta.len()));
        }
    }
    eligible.sort_by(|a, b| a.0.cmp(&b.0));

    if delete {
        for (path, _) in &eligible {
            // `remove_file` unlinks a symlink and leaves its target in place.
            fs::remove_file(path).with_context(|| format!("unlinking {}", path.display()))?;
        }
    }
    Ok(eligible)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, FileTypeExt};
    use std::process::Command;
    use std::time::{Duration, SystemTime};

    use index_format::Entry;
    use tempfile::TempDir;

    use super::{parse_grace, plan, report};
    use crate::store::{self, Publisher};
    use crate::testing::{self, Fixture};

    fn setup() -> (TempDir, Fixture) {
        let dir = tempfile::tempdir().unwrap();
        let entries = testing::synthetic_records(2)
            .into_iter()
            .map(Entry::Live)
            .collect();
        let fixture =
            testing::Fixture::create(dir.path(), testing::test_key(7), 16384, 1 << 20, entries)
                .unwrap();
        (dir, fixture)
    }

    fn set_mtime(path: &std::path::Path, when: SystemTime) -> SystemTime {
        let secs = when
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let out = Command::new("touch")
            .args(["-h", "-d", &format!("@{secs}")])
            .arg(path)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "touch {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        fs_mtime(path)
    }

    fn fs_mtime(path: &std::path::Path) -> SystemTime {
        std::fs::symlink_metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn grace_parses_hours_and_rejects_a_bare_suffix() {
        assert_eq!(parse_grace("24h").unwrap(), Duration::from_secs(24 * 3600));
        assert_eq!(parse_grace("90s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_grace("0").unwrap(), Duration::from_secs(0));
        assert!(parse_grace("h").is_err());
        assert!(parse_grace("nope").is_err());
    }

    #[test]
    fn dry_run_lists_an_old_leftover_and_deletes_nothing() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let leftover = store::segments_dir(data).join("leftover.bin");
        std::fs::write(&leftover, b"old-pack").unwrap();
        let mtime = set_mtime(
            &leftover,
            SystemTime::now() - Duration::from_secs(48 * 3600),
        );
        let now = mtime + Duration::from_secs(48 * 3600);
        let manifest_before = std::fs::read(store::manifest_path(data)).unwrap();
        let pack = store::pack_path(data, fixture.manifest.segments[0].seq);
        let pack_before = std::fs::read(&pack).unwrap();

        let planned = plan(
            data,
            &fixture.public_key(),
            Duration::from_secs(24 * 3600),
            now,
            false,
        )
        .unwrap();
        let text = report(&planned, false);

        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].0, leftover);
        assert_eq!(planned[0].1, 8);
        assert!(text.contains(&format!("8 {}", leftover.display())));
        assert!(text.ends_with("would delete 1 files, 8 bytes\n"));
        assert_eq!(std::fs::read(&leftover).unwrap(), b"old-pack");
        assert_eq!(
            std::fs::read(store::manifest_path(data)).unwrap(),
            manifest_before
        );
        assert_eq!(std::fs::read(&pack).unwrap(), pack_before);
    }

    #[test]
    fn delete_removes_only_the_old_leftover() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let segments = store::segments_dir(data);
        let leftover = segments.join("leftover.bin");
        let young = segments.join("young.bin");
        let tmp = segments.join(".s00000000000000000009.seg.tmp");
        std::fs::write(&leftover, b"old-pack").unwrap();
        std::fs::write(&young, b"still-writing").unwrap();
        std::fs::write(&tmp, b"tmp").unwrap();
        let old = set_mtime(
            &leftover,
            SystemTime::now() - Duration::from_secs(48 * 3600),
        );
        set_mtime(&tmp, old);
        let now = old + Duration::from_secs(48 * 3600);
        set_mtime(&young, now);
        let pack = store::pack_path(data, fixture.manifest.segments[0].seq);
        set_mtime(&pack, old);
        let pack_before = std::fs::read(&pack).unwrap();
        let manifest_before = std::fs::read(store::manifest_path(data)).unwrap();
        let lock = data.join(store::LOCK_FILE);
        let lock_before = std::fs::read(&lock).unwrap();
        let search = data.join("search");
        std::fs::create_dir(&search).unwrap();
        std::fs::write(search.join("gen"), b"index").unwrap();

        let grace = Duration::from_secs(24 * 3600);
        let planned = plan(data, &fixture.public_key(), grace, now, true).unwrap();
        let text = report(&planned, true);

        assert_eq!(planned.len(), 2, "{planned:?}");
        assert!(!leftover.exists());
        assert!(!tmp.exists());
        assert_eq!(std::fs::read(&young).unwrap(), b"still-writing");
        assert_eq!(std::fs::read(&pack).unwrap(), pack_before);
        assert_eq!(
            std::fs::read(store::manifest_path(data)).unwrap(),
            manifest_before
        );
        assert_eq!(std::fs::read(&lock).unwrap(), lock_before);
        assert_eq!(std::fs::read(search.join("gen")).unwrap(), b"index");
        assert!(text.contains("deleted 2 files, 11 bytes\n"));
    }

    #[test]
    fn a_file_exactly_at_the_grace_boundary_stays() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let boundary = store::segments_dir(data).join("boundary.bin");
        std::fs::write(&boundary, b"edge").unwrap();
        let mtime = set_mtime(
            &boundary,
            SystemTime::now() - Duration::from_secs(24 * 3600),
        );
        let now = mtime + Duration::from_secs(24 * 3600);
        let planned = plan(
            data,
            &fixture.public_key(),
            Duration::from_secs(24 * 3600),
            now,
            true,
        )
        .unwrap();
        assert!(planned.is_empty());
        assert_eq!(std::fs::read(&boundary).unwrap(), b"edge");
    }

    #[test]
    fn a_future_mtime_stays_and_grace_zero_collects_the_past() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let future = store::segments_dir(data).join("future.bin");
        let past = store::segments_dir(data).join("past.bin");
        std::fs::write(&future, b"later").unwrap();
        std::fs::write(&past, b"earlier").unwrap();
        let past_mtime = set_mtime(&past, SystemTime::now() - Duration::from_secs(5));
        let now = past_mtime + Duration::from_secs(1);
        set_mtime(&future, now + Duration::from_secs(3600));
        let planned = plan(data, &fixture.public_key(), Duration::ZERO, now, true).unwrap();
        assert_eq!(planned.len(), 1);
        assert!(!past.exists());
        assert_eq!(std::fs::read(&future).unwrap(), b"later");
    }

    #[test]
    fn a_bad_key_deletes_nothing() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let leftover = store::segments_dir(data).join("leftover.bin");
        std::fs::write(&leftover, b"old-pack").unwrap();
        let mtime = set_mtime(
            &leftover,
            SystemTime::now() - Duration::from_secs(48 * 3600),
        );
        let now = mtime + Duration::from_secs(48 * 3600);
        let err = plan(
            data,
            &testing::test_key(9).verifying_key(),
            Duration::from_secs(24 * 3600),
            now,
            true,
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("installed manifest does not verify"),
            "{err:#}"
        );
        assert_eq!(std::fs::read(&leftover).unwrap(), b"old-pack");
        let _ = fixture;
    }

    #[test]
    fn a_held_lock_deletes_nothing() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let leftover = store::segments_dir(data).join("leftover.bin");
        std::fs::write(&leftover, b"old-pack").unwrap();
        let mtime = set_mtime(
            &leftover,
            SystemTime::now() - Duration::from_secs(48 * 3600),
        );
        let now = mtime + Duration::from_secs(48 * 3600);
        let holder = Publisher::open(data).unwrap();
        let err = plan(
            data,
            &fixture.public_key(),
            Duration::from_secs(24 * 3600),
            now,
            true,
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("publisher lock is held"),
            "{err:#}"
        );
        assert_eq!(std::fs::read(&leftover).unwrap(), b"old-pack");
        drop(holder);
        let planned = plan(
            data,
            &fixture.public_key(),
            Duration::from_secs(24 * 3600),
            now,
            true,
        )
        .unwrap();
        assert_eq!(planned.len(), 1);
        assert!(!leftover.exists());
    }

    #[test]
    fn a_missing_directory_or_manifest_creates_nothing() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("no-such-data");
        let key = testing::test_key(7).verifying_key();
        let err = plan(
            &missing,
            &key,
            Duration::from_secs(1),
            SystemTime::now(),
            true,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("does not exist"), "{err:#}");
        assert!(!missing.exists());
        assert!(!missing.join(store::LOCK_FILE).exists());

        let empty = root.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        let err = plan(
            &empty,
            &key,
            Duration::from_secs(1),
            SystemTime::now(),
            true,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("is missing"), "{err:#}");
        assert!(!empty.join(store::LOCK_FILE).exists());
        assert!(!store::segments_dir(&empty).exists());
    }

    #[test]
    fn a_symlink_child_is_unlinked_without_its_target() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let target = dir.path().join("outside-target");
        std::fs::write(&target, b"keep-me").unwrap();
        let link = store::segments_dir(data).join("old-link");
        symlink(&target, &link).unwrap();
        let link_mtime = set_mtime(&link, SystemTime::now() - Duration::from_secs(48 * 3600));
        let now = link_mtime + Duration::from_secs(48 * 3600);
        // The target is young. Following the link would see that and keep it.
        set_mtime(&target, now);

        let planned = plan(
            data,
            &fixture.public_key(),
            Duration::from_secs(24 * 3600),
            now,
            true,
        )
        .unwrap();
        assert_eq!(planned.len(), 1);
        assert!(link.symlink_metadata().is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep-me");
    }

    #[test]
    fn a_subdirectory_and_a_fifo_stay() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let segments = store::segments_dir(data);
        let nested = segments.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let inner = nested.join("old.dat");
        std::fs::write(&inner, b"inside").unwrap();
        let fifo = segments.join("old.fifo");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let old = set_mtime(&inner, SystemTime::now() - Duration::from_secs(48 * 3600));
        set_mtime(&nested, old);
        set_mtime(&fifo, old);
        let now = old + Duration::from_secs(48 * 3600);

        let planned = plan(
            data,
            &fixture.public_key(),
            Duration::from_secs(24 * 3600),
            now,
            true,
        )
        .unwrap();
        assert!(planned.is_empty(), "{planned:?}");
        assert_eq!(std::fs::read(&inner).unwrap(), b"inside");
        assert!(fifo.symlink_metadata().unwrap().file_type().is_fifo());
    }

    #[test]
    fn a_symlinked_segments_directory_is_followed() {
        let (dir, fixture) = setup();
        let data = dir.path();
        let segments = store::segments_dir(data);
        let real = dir.path().join("real-segments");
        std::fs::rename(&segments, &real).unwrap();
        symlink(&real, &segments).unwrap();
        let leftover = real.join("leftover.bin");
        std::fs::write(&leftover, b"moved").unwrap();
        let mtime = set_mtime(
            &leftover,
            SystemTime::now() - Duration::from_secs(48 * 3600),
        );
        let now = mtime + Duration::from_secs(48 * 3600);
        let pack = store::pack_path(data, fixture.manifest.segments[0].seq);
        let pack_before = std::fs::read(&pack).unwrap();

        let planned = plan(
            data,
            &fixture.public_key(),
            Duration::from_secs(24 * 3600),
            now,
            true,
        )
        .unwrap();
        assert_eq!(planned.len(), 1);
        assert!(!leftover.exists());
        assert!(segments
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&pack).unwrap(), pack_before);
    }
}
