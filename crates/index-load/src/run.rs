//! One command: build the index, start the server, drive every scenario, write the report.

use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::cli::Args;
use crate::drive::{self, Ctx, DriveOut, ReloadMark, ReloadSpec};
use crate::generate::{self, Catalog};
use crate::plan::{self, Scenario};
use crate::procinfo::{self, Sample};
use crate::report::{self, ReloadRow, RunOutput, ScenarioRow};
use crate::server::{self, Server};
use crate::stats::{self, Summary};

pub fn execute(args: &Args) -> Result<u8> {
    if !args.http.ip().is_loopback() || !args.udp.ip().is_loopback() {
        bail!(
            "http and udp must be loopback addresses, got {} and {}",
            args.http,
            args.udp
        );
    }
    if args.http.port() == 0 || args.udp.port() == 0 {
        bail!("http and udp ports must be fixed; port 0 is rejected");
    }
    if same_path(&args.data, &args.out_dir) {
        bail!("data and out-dir must be different directories");
    }
    if args.sweep && args.sweep_window_secs == 0 {
        bail!("sweep window must be at least 1 second");
    }
    procinfo::require_pin_room()?;
    if !args.sweep && args.out_dir.join("result.json").exists() {
        bail!(
            "refusing to overwrite {} (the counting result stays; pass a new --out-dir)",
            args.out_dir.join("result.json").display()
        );
    }

    let catalog = Arc::new(generate::build(args)?);
    let mut server = Server::spawn(&args.server, &args.data, &catalog, args.http, args.udp)?;
    procinfo::pin(plan::GENERATOR_CPUS).context("pinning the generator to CPUs 8-11")?;
    let pid = server.pid();
    let log_path = server.log_path.clone();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(plan::GENERATOR_THREADS)
        .thread_name("index-load")
        .enable_all()
        .build()
        .context("starting the generator runtime")?;
    if args.sweep {
        let sweep = rt.block_on(crate::sweep::run(
            args,
            Arc::clone(&catalog),
            pid,
            &log_path,
        ));
        let died = server.exited();
        server.shutdown();
        let code = crate::sweep::write(args, &catalog, &sweep, died)?;
        eprintln!("index-load: sweep written (exit {code})");
        return Ok(code);
    }
    let mut output = rt.block_on(measure(args, Arc::clone(&catalog), pid, &log_path));
    let died = server.exited();
    server.shutdown();
    if died && output.stopped_early.is_none() {
        output.stopped_early = Some(format!(
            "server process exited\n{}",
            server::tail_file(&log_path, 40)
        ));
    }
    report::write(args, &catalog, &output)?;
    let code = exit_code(&output);
    eprintln!(
        "index-load: {} (exit {code})",
        if output.passed() { "PASS" } else { "FAIL" }
    );
    Ok(code)
}

fn exit_code(output: &RunOutput) -> u8 {
    if output.stopped_early.is_some() {
        1
    } else if output.passed() {
        0
    } else {
        2
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

async fn measure(args: &Args, catalog: Arc<Catalog>, pid: u32, log_path: &Path) -> RunOutput {
    let http = match drive::http_client() {
        Ok(http) => http,
        Err(err) => return stop(err.to_string()),
    };
    let udp = match drive::UdpClient::bind(args.udp).await {
        Ok(udp) => udp,
        Err(err) => return stop(format!("{err:#}")),
    };
    let ctx = Ctx {
        http,
        base: format!("http://{}", args.http),
        udp,
        cat: Arc::clone(&catalog),
        seed: args.seed,
    };
    if let Err(err) = wait_ready(&ctx, catalog.sequence, pid, log_path).await {
        return stop(err.to_string());
    }

    let mut scenarios = Vec::new();
    let mut stopped_early = None;
    for scenario in plan::SCENARIOS {
        if stopped_early.is_some() {
            break;
        }
        if matches!(scenario.id, "http-announce" | "udp-announce" | "mixed") {
            eprintln!("index-load: warming {} announce hashes", plan::HOT_ANNOUNCE);
            if let Err(err) = drive::warmup(&ctx).await {
                stopped_early = Some(format!(
                    "warmup before {}: {err:#}\n{}",
                    scenario.id,
                    server::tail_file(log_path, 40)
                ));
                break;
            }
        }
        eprintln!(
            "index-load: {id} at {rate}/s for {secs}s",
            id = scenario.id,
            rate = scenario.offered_rps,
            secs = args.window_secs
        );
        let reload = (scenario.id == "mixed").then(|| ReloadSpec {
            data: args.data.clone(),
            pid,
            expect_seq: catalog.successor_sequence,
        });
        let row = match drive_one(
            &ctx,
            scenario,
            args.window_secs,
            pid,
            reload,
            catalog.successor_sequence,
        )
        .await
        {
            Ok(row) => row,
            Err(err) => {
                stopped_early = Some(format!(
                    "{}: {err:#}\n{}",
                    scenario.id,
                    server::tail_file(log_path, 40)
                ));
                break;
            }
        };
        eprintln!(
            "index-load: {id} {rps:.1} req/s p50 {p50:.2} ms p99 {p99:.2} ms errors {errors} server {cores:.2} cores {verdict}",
            id = row.id,
            rps = row.summary.rps,
            p50 = row.summary.p50_us as f64 / 1000.0,
            p99 = row.summary.p99_us as f64 / 1000.0,
            errors = row.summary.errors,
            cores = row.server_cores,
            verdict = if row.passed { "pass" } else { "FAIL" }
        );
        scenarios.push(row);
        if !procinfo::alive(pid) {
            stopped_early = Some(format!(
                "server exited during {}\n{}",
                scenario.id,
                server::tail_file(log_path, 40)
            ));
            break;
        }
    }

    let abuse = if stopped_early.is_none() {
        eprintln!("index-load: abuse cases");
        crate::abuse::run_all(
            &ctx,
            pid,
            crate::abuse::AbusePlan {
                http: args.http,
                udp: args.udp,
                idle: args.abuse_idle,
                slow: args.abuse_slow,
                flood: args.abuse_flood,
                udp_bad: args.abuse_udp,
                hold: Duration::from_secs(args.abuse_hold_secs),
            },
        )
        .await
    } else {
        Vec::new()
    };
    for case in &abuse {
        eprintln!(
            "index-load: abuse {id} rss {before:.1} -> {after:.1} MiB {verdict}",
            id = case.id,
            before = case.rss_before_kib as f64 / 1024.0,
            after = case.rss_after_kib as f64 / 1024.0,
            verdict = if case.passed { "pass" } else { "FAIL" }
        );
    }
    RunOutput {
        scenarios,
        abuse,
        stopped_early,
    }
}

fn stop(msg: String) -> RunOutput {
    RunOutput {
        scenarios: Vec::new(),
        abuse: Vec::new(),
        stopped_early: Some(msg),
    }
}

pub(crate) async fn wait_ready(ctx: &Ctx, seq: u64, pid: u32, log_path: &Path) -> Result<()> {
    // `/healthz` answers 200 with the sequence in its body. The sequence header
    // is on `/manifest`, which is what a reload watches.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut last: String;
    loop {
        if !procinfo::alive(pid) {
            bail!(
                "server exited before ready\n{}",
                server::tail_file(log_path, 40)
            );
        }
        last = match probe_ready(ctx).await {
            Ok(got) if got == seq => return Ok(()),
            Ok(got) => format!("sequence {got}, want {seq}"),
            Err(err) => err,
        };
        if tokio::time::Instant::now() >= deadline {
            bail!(
                "server not ready after 20s ({last})\n{}",
                server::tail_file(log_path, 40)
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn probe_ready(ctx: &Ctx) -> Result<u64, String> {
    let health = ctx
        .http
        .get(format!("{}/healthz", ctx.base))
        .send()
        .await
        .map_err(|err| err.to_string())?;
    if health.status().as_u16() != 200 {
        return Err(format!("healthz {}", health.status()));
    }
    let _ = health.bytes().await;
    let manifest = ctx
        .http
        .get(format!("{}/manifest", ctx.base))
        .send()
        .await
        .map_err(|err| err.to_string())?;
    if manifest.status().as_u16() != 200 {
        return Err(format!("manifest {}", manifest.status()));
    }
    let header = manifest
        .headers()
        .get("x-manifest-sequence")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let _ = manifest.bytes().await;
    header
        .parse()
        .map_err(|_| format!("sequence header {header:?}"))
}

async fn drive_one(
    ctx: &Ctx,
    scenario: &Scenario,
    window_secs: u64,
    pid: u32,
    reload: Option<ReloadSpec>,
    successor_sequence: u64,
) -> Result<ScenarioRow> {
    let watch = RssWatch::start(pid);
    let clk = procinfo::clock_ticks();
    let self_pid = process::id();
    let server_before = procinfo::sample(pid).context("sampling the server before the scenario")?;
    let gen_before =
        procinfo::sample(self_pid).context("sampling the generator before the scenario")?;
    let started = Instant::now();
    let driven = drive::drive(
        ctx,
        scenario.id,
        scenario.offered_rps,
        window_secs,
        reload,
        None,
    )
    .await?;
    let wall = started.elapsed();
    let server_after = procinfo::sample(pid).context("sampling the server after the scenario")?;
    let gen_after =
        procinfo::sample(self_pid).context("sampling the generator after the scenario")?;
    let peak = watch.finish();
    Ok(judge(
        scenario,
        &driven,
        window_secs,
        successor_sequence,
        cores_between(&server_before, &server_after, wall, clk),
        cores_between(&gen_before, &gen_after, wall, clk),
        peak,
    ))
}

fn cores_between(before: &Sample, after: &Sample, wall: Duration, clk: u64) -> f64 {
    procinfo::cores(after.cpu_ticks.saturating_sub(before.cpu_ticks), wall, clk)
}

struct RssWatch {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<u64>>,
}

impl RssWatch {
    fn start(pid: u32) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let mut peak = 0u64;
            loop {
                if let Ok(sample) = procinfo::sample(pid) {
                    peak = peak.max(sample.rss_kib);
                }
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            peak
        });
        RssWatch {
            stop,
            handle: Some(handle),
        }
    }

    fn finish(mut self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        self.handle
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or(0)
    }
}

impl Drop for RssWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub(crate) struct TimedDrive {
    pub driven: DriveOut,
    pub server_cores: f64,
    pub generator_cores: f64,
}

pub(crate) async fn time_drive(
    ctx: &Ctx,
    id: &str,
    offered: u64,
    window_secs: u64,
    pid: u32,
    reload: Option<ReloadSpec>,
    issue_limit: Option<Duration>,
) -> Result<TimedDrive> {
    let clk = procinfo::clock_ticks();
    let self_pid = process::id();
    let server_before = procinfo::sample(pid).context("sampling the server before the step")?;
    let gen_before =
        procinfo::sample(self_pid).context("sampling the generator before the step")?;
    let started = Instant::now();
    let driven = drive::drive(ctx, id, offered, window_secs, reload, issue_limit).await?;
    let wall = started.elapsed();
    let server_after = procinfo::sample(pid).context("sampling the server after the step")?;
    let gen_after = procinfo::sample(self_pid).context("sampling the generator after the step")?;
    Ok(TimedDrive {
        driven,
        server_cores: cores_between(&server_before, &server_after, wall, clk),
        generator_cores: cores_between(&gen_before, &gen_after, wall, clk),
    })
}

pub(crate) fn judge(
    scenario: &Scenario,
    driven: &DriveOut,
    window_secs: u64,
    successor_sequence: u64,
    server_cores: f64,
    generator_cores: f64,
    peak_rss_kib: u64,
) -> ScenarioRow {
    let expected = scenario.offered_rps.saturating_mul(window_secs);
    let (summary, reload) = if scenario.id == "mixed" {
        mixed_summary(&driven.samples, driven.reload.as_ref(), successor_sequence)
    } else {
        (stats::summarize(&driven.samples, None), None)
    };
    let limited = plan::generator_was_limit(summary.queue_p50_us, summary.p99_us, server_cores);
    let count_ok = expected > 0 && summary.n == expected;
    let mut notes = driven.notes.clone();
    if !count_ok {
        notes.push(format!("issued {} slots, expected {expected}", summary.n));
    }
    if limited {
        notes.push(
            "generator was the limit: median scheduled-to-send exceeded half of p99 while the server used under 4 cores"
                .into(),
        );
    }
    let passed =
        stats::meets(&summary, scenario.pass_rps, scenario.pass_p99_us) && count_ok && !limited;
    ScenarioRow {
        id: scenario.id.to_string(),
        offered_rps: scenario.offered_rps,
        pass_rps: scenario.pass_rps,
        pass_p99_us: scenario.pass_p99_us,
        why: scenario.why.to_string(),
        summary,
        server_cores,
        generator_cores,
        peak_rss_kib,
        generator_limited: limited,
        passed,
        notes,
        reload,
    }
}

fn mixed_summary(
    samples: &[stats::Sample],
    mark: Option<&ReloadMark>,
    successor_sequence: u64,
) -> (Summary, Option<ReloadRow>) {
    let Some(mark) = mark else {
        return (
            stats::summarize(samples, None),
            Some(failed_reload("reload did not run")),
        );
    };
    let (start, end) = reload_window(mark);
    let during_samples: Vec<_> = samples
        .iter()
        .copied()
        .filter(|sample| sample.scheduled_us >= start && sample.scheduled_us <= end)
        .collect();
    let during = stats::summarize(&during_samples, Some((start, end)));
    let summary = stats::summarize(samples, Some((start, end)));
    let passed = mark.error.is_none()
        && mark.adopted_us.is_some()
        && mark.after_seq == mark.before_seq.saturating_add(1)
        && mark.after_seq == successor_sequence
        && during.n > 0
        && during.errors == 0
        && during.p99_us <= plan::RELOAD_P99_US;
    (
        summary,
        Some(ReloadRow {
            sighup_us: mark.sighup_us,
            adopted_us: mark.adopted_us,
            window_end_us: end,
            before_seq: mark.before_seq,
            after_seq: mark.after_seq,
            during,
            passed,
            error: mark.error.clone(),
        }),
    )
}

fn reload_window(mark: &ReloadMark) -> (u64, u64) {
    let floor_end = mark.sighup_us.saturating_add(plan::RELOAD_FLOOR_US);
    let adopted = mark.adopted_us.unwrap_or(floor_end);
    (mark.sighup_us, adopted.max(floor_end))
}

fn failed_reload(error: &str) -> ReloadRow {
    ReloadRow {
        sighup_us: 0,
        adopted_us: None,
        window_end_us: 0,
        before_seq: 0,
        after_seq: 0,
        during: Summary {
            n: 0,
            ok: 0,
            errors: 0,
            retry_later: 0,
            retry_later_excused: 0,
            rps: 0.0,
            p50_us: 0,
            p99_us: 0,
            queue_p50_us: 0,
            span_us: 0,
        },
        passed: false,
        error: Some(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::{Outcome, Sample};

    fn samples(
        n: u64,
        offered: u64,
        queue_us: u64,
        latency_us: u64,
        outcome_at: Option<(u64, Outcome)>,
    ) -> Vec<Sample> {
        (0..n)
            .map(|i| {
                let scheduled = (i as f64 / offered as f64 * 1_000_000.0) as u64;
                let outcome = outcome_at
                    .filter(|(at, _)| *at == i)
                    .map(|(_, outcome)| outcome)
                    .unwrap_or(Outcome::Ok);
                Sample {
                    scheduled_us: scheduled,
                    send_us: scheduled + queue_us,
                    done_us: scheduled + latency_us,
                    outcome,
                }
            })
            .collect()
    }

    fn driven(samples: Vec<Sample>, reload: Option<ReloadMark>) -> DriveOut {
        DriveOut {
            samples,
            notes: Vec::new(),
            reload,
            truncated: false,
        }
    }

    #[test]
    fn a_fast_open_loop_meets_the_uniform_bar() {
        let scenario = plan::scenario("item-hit-uniform");
        let n = scenario.offered_rps * 12;
        let row = judge(
            scenario,
            &driven(samples(n, scenario.offered_rps, 100, 1_000, None), None),
            12,
            3,
            6.0,
            1.0,
            100_000,
        );
        assert!(row.passed, "{:?}", row.summary);
        assert!(!row.generator_limited);
        assert!(row.reload.is_none());
    }

    #[test]
    fn generator_limit_is_not_a_pass() {
        let scenario = plan::scenario("item-hit-uniform");
        let n = scenario.offered_rps * 12;
        let row = judge(
            scenario,
            &driven(
                samples(n, scenario.offered_rps, 80_000, 100_000, None),
                None,
            ),
            12,
            3,
            0.5,
            3.5,
            100_000,
        );
        assert!(row.generator_limited);
        assert!(!row.passed);
        assert!(stats::meets(
            &row.summary,
            scenario.pass_rps,
            scenario.pass_p99_us
        ));
    }

    #[test]
    fn retry_later_inside_the_reload_window_is_excused() {
        let scenario = plan::scenario("mixed");
        let n = scenario.offered_rps;
        let mark = ReloadMark {
            sighup_us: 500_000,
            adopted_us: Some(700_000),
            before_seq: 2,
            after_seq: 3,
            error: None,
        };
        let inside = samples(
            n,
            scenario.offered_rps,
            100,
            1_000,
            Some((25, Outcome::RetryLater)),
        );
        let row = judge(
            scenario,
            &driven(inside, Some(mark.clone())),
            1,
            3,
            6.0,
            1.0,
            100_000,
        );
        assert_eq!(row.summary.errors, 0);
        assert_eq!(row.summary.retry_later_excused, 1);
        assert!(row.passed, "{:?}", row.summary);
        assert!(row.reload.unwrap().passed);

        let outside = samples(
            n,
            scenario.offered_rps,
            100,
            1_000,
            Some((0, Outcome::RetryLater)),
        );
        let row = judge(
            scenario,
            &driven(outside, Some(mark)),
            1,
            3,
            6.0,
            1.0,
            100_000,
        );
        assert_eq!(row.summary.errors, 1);
        assert!(!row.passed);
    }

    #[test]
    fn a_missing_reload_fails_mixed() {
        let scenario = plan::scenario("mixed");
        let n = scenario.offered_rps;
        let row = judge(
            scenario,
            &driven(samples(n, scenario.offered_rps, 100, 1_000, None), None),
            1,
            3,
            6.0,
            1.0,
            100_000,
        );
        assert!(row.passed);
        let reload = row.reload.expect("mixed always records a reload");
        assert!(!reload.passed);
    }

    #[test]
    fn exit_code_prefers_an_incomplete_run() {
        let complete = RunOutput {
            scenarios: Vec::new(),
            abuse: Vec::new(),
            stopped_early: None,
        };
        assert_eq!(exit_code(&complete), 0);
        let missed = RunOutput {
            scenarios: vec![ScenarioRow {
                id: "item-miss".into(),
                offered_rps: 1,
                pass_rps: 1,
                pass_p99_us: 1,
                why: String::new(),
                summary: stats::summarize(&[], None),
                server_cores: 0.0,
                generator_cores: 0.0,
                peak_rss_kib: 0,
                generator_limited: false,
                passed: false,
                notes: Vec::new(),
                reload: None,
            }],
            abuse: Vec::new(),
            stopped_early: None,
        };
        assert_eq!(exit_code(&missed), 2);
        let mut dead = missed;
        dead.stopped_early = Some("died".into());
        assert_eq!(exit_code(&dead), 1);
    }
}
