//! Capacity sweep. No pass/fail. The counting thresholds are not consulted.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use crate::cli::Args;
use crate::drive::{self, Ctx, ReloadSpec};
use crate::generate::Catalog;
use crate::plan;
use crate::procinfo;
use crate::run;
use crate::server;
use crate::stats::{self, Summary};

const IDS: &[&str] = &[
    "item-hit-uniform",
    "infohash-hit-uniform",
    "chunk-whole",
    "torznab-rare",
    "http-announce",
    "udp-announce",
    "mixed",
];

/// A step holds at or under this tail. Exceeding it stops the scenario.
const P99_US: u64 = 1_000_000;
/// Stop once errors are more than this percent of issued requests.
const ERROR_PERCENT: u64 = 1;
const MAX_DOUBLINGS: u32 = 16;
/// Extra seconds after the window before a fallen-behind step stops issuing.
const OVERRUN_SECS: u64 = 2;

#[derive(Clone, Debug)]
pub struct Step {
    pub offered: u64,
    pub achieved_rps: f64,
    pub p99_us: u64,
    pub n: u64,
    pub errors: u64,
    pub retry_later: u64,
    pub server_cores: f64,
    pub generator_cores: f64,
    pub queue_p50_us: u64,
    pub generator_limited: bool,
    pub truncated: bool,
    pub held: bool,
    pub notes: Vec<String>,
}

pub struct Series {
    pub id: String,
    pub steps: Vec<Step>,
    pub saturated: String,
}

pub struct SweepOutput {
    pub series: Vec<Series>,
    pub reload_note: String,
    pub afterwards: String,
    pub alive: bool,
    pub finding: Option<String>,
}

pub async fn run(args: &Args, catalog: Arc<Catalog>, pid: u32, log_path: &Path) -> SweepOutput {
    let http = match drive::http_client() {
        Ok(http) => http,
        Err(err) => return dead(format!("http client: {err:#}")),
    };
    let udp = match drive::UdpClient::bind(args.udp).await {
        Ok(udp) => udp,
        Err(err) => return dead(format!("udp client: {err:#}")),
    };
    let ctx = Ctx {
        http,
        base: format!("http://{}", args.http),
        udp,
        cat: Arc::clone(&catalog),
        seed: args.seed,
    };
    if let Err(err) = run::wait_ready(&ctx, catalog.sequence, pid, log_path).await {
        return dead(err.to_string());
    }

    let window = args.sweep_window_secs;
    let limit = Some(Duration::from_secs(window + OVERRUN_SECS));
    let mut series = Vec::new();
    let mut finding = None;
    let mut reload_note =
        String::from("Mixed steps below are steady state. The one reload is described with them.");

    for id in IDS {
        if finding.is_some() {
            break;
        }
        if !procinfo::alive(pid) {
            finding = Some(format!(
                "server exited before {id}\n{}",
                server::tail_file(log_path, 40)
            ));
            break;
        }
        if matches!(*id, "http-announce" | "udp-announce") {
            eprintln!(
                "index-load: sweep warming {} announce hashes",
                plan::HOT_ANNOUNCE
            );
            if let Err(err) = drive::warmup(&ctx).await {
                finding = Some(format!(
                    "warmup before {id}: {err:#}\n{}",
                    server::tail_file(log_path, 40)
                ));
                break;
            }
        }
        if *id == "mixed" {
            reload_note = reload_once(&ctx, args, pid, catalog.successor_sequence, log_path).await;
        }

        let mut steps = Vec::new();
        let mut offered = offered_of(id);
        for _ in 0..MAX_DOUBLINGS {
            if !procinfo::alive(pid) {
                finding = Some(format!(
                    "server exited during {id} at {offered}/s\n{}",
                    server::tail_file(log_path, 40)
                ));
                break;
            }
            eprintln!("index-load: sweep {id} at {offered}/s for {window}s");
            let timed = match run::time_drive(&ctx, id, offered, window, pid, None, limit).await {
                Ok(timed) => timed,
                Err(err) => {
                    finding = Some(format!(
                        "{id} at {offered}/s: {err:#}\n{}",
                        server::tail_file(log_path, 40)
                    ));
                    break;
                }
            };
            let summary = stats::summarize(&timed.driven.samples, None);
            let step = step_from(offered, &summary, &timed, timed.driven.truncated);
            let held = step.held;
            eprintln!(
                "index-load: sweep {id} {offered}/s achieved {rps:.1} p99 {p99:.0} ms errors {errors}/{n} server {cores:.2} cores {state}",
                rps = step.achieved_rps,
                p99 = step.p99_us as f64 / 1000.0,
                errors = step.errors,
                n = step.n,
                cores = step.server_cores,
                state = if held { "held" } else { "stopped" }
            );
            steps.push(step);
            if !held {
                break;
            }
            let next = offered.saturating_mul(2);
            if next <= offered {
                break;
            }
            offered = next;
        }
        let saturated = saturate(id, &steps);
        series.push(Series {
            id: (*id).to_string(),
            steps,
            saturated,
        });
        if finding.is_some() {
            break;
        }
    }

    let (afterwards, alive) = if procinfo::alive(pid) {
        let item = drive::probe_item(&ctx, 0).await;
        let udp = drive::admit_udp(&ctx, 0).await;
        let line = format!(
            "item: {}; udp: {}",
            item.detail,
            match &udp {
                Ok(detail) => detail.clone(),
                Err(detail) => detail.clone(),
            }
        );
        let alive = item.ok && udp.is_ok();
        if !alive && finding.is_none() {
            finding = Some(format!(
                "server did not answer after the sweep: {line}\n{}",
                server::tail_file(log_path, 40)
            ));
        }
        (line, alive && procinfo::alive(pid))
    } else {
        let line = format!(
            "server process was gone\n{}",
            server::tail_file(log_path, 40)
        );
        if finding.is_none() {
            finding = Some(line.clone());
        }
        (line, false)
    };

    SweepOutput {
        series,
        reload_note,
        afterwards,
        alive,
        finding,
    }
}

fn dead(detail: String) -> SweepOutput {
    SweepOutput {
        series: Vec::new(),
        reload_note: String::new(),
        afterwards: detail.clone(),
        alive: false,
        finding: Some(detail),
    }
}

async fn reload_once(ctx: &Ctx, args: &Args, pid: u32, expect_seq: u64, log_path: &Path) -> String {
    eprintln!("index-load: sweep installing the successor and sending SIGHUP");
    let spec = ReloadSpec {
        data: args.data.clone(),
        pid,
        expect_seq,
    };
    match run::time_drive(ctx, "mixed", 40, 2, pid, Some(spec), None).await {
        Ok(timed) => match timed.driven.reload {
            Some(mark) => format!(
                "Before the mixed steps, a 2 s mixed window at 40/s installed the successor and sent SIGHUP. Sequence {} -> {} (adopted {}). Later mixed steps do not reload, so announces stay cold until this socket's membership bucket admits them (per-source 32/s; the shared membership rate is 256/s).",
                mark.before_seq,
                mark.after_seq,
                mark.adopted_us
                    .map(|us| format!("{:.0} ms", us as f64 / 1000.0))
                    .unwrap_or_else(|| "never".into())
            ),
            None => "The mixed reload did not record a mark. Later mixed steps ran without one."
                .into(),
        },
        Err(err) => format!(
            "The mixed reload failed ({err:#}). Later mixed steps still ran.\n{}",
            server::tail_file(log_path, 20)
        ),
    }
}

fn step_from(offered: u64, summary: &Summary, timed: &run::TimedDrive, truncated: bool) -> Step {
    let limited =
        plan::generator_was_limit(summary.queue_p50_us, summary.p99_us, timed.server_cores);
    Step {
        offered,
        achieved_rps: summary.rps,
        p99_us: summary.p99_us,
        n: summary.n,
        errors: summary.errors,
        retry_later: summary.retry_later,
        server_cores: timed.server_cores,
        generator_cores: timed.generator_cores,
        queue_p50_us: summary.queue_p50_us,
        generator_limited: limited,
        truncated,
        held: holds(summary, truncated),
        notes: timed.driven.notes.clone(),
    }
}

fn holds(summary: &Summary, truncated: bool) -> bool {
    !truncated
        && summary.n > 0
        && summary.p99_us <= P99_US
        && summary.errors.saturating_mul(100) <= summary.n.saturating_mul(ERROR_PERCENT)
}

pub fn saturate(id: &str, steps: &[Step]) -> String {
    let Some(failed_or_last) = steps.last() else {
        return "no step completed".into();
    };
    if failed_or_last.held {
        return format!(
            "knee not reached at {}/s (p99 {:.0} ms, server {:.2} cores, generator {:.2} cores)",
            failed_or_last.offered,
            ms(failed_or_last.p99_us),
            failed_or_last.server_cores,
            failed_or_last.generator_cores
        );
    }
    let held_step = steps.iter().rev().find(|step| step.held);
    let why = cause(id, failed_or_last, held_step);
    let over = if failed_or_last.truncated {
        ", issuing stopped at the overrun deadline"
    } else {
        ""
    };
    match steps.iter().rev().find(|step| step.held) {
        Some(held) => format!(
            "{why}. Last held {}/s at p99 {:.0} ms, server {:.2} cores, generator {:.2} cores. Next {}/s had p99 {:.0} ms, errors {}/{}, retry-later {}, server {:.2} cores, generator {:.2} cores{over}",
            held.offered,
            ms(held.p99_us),
            held.server_cores,
            held.generator_cores,
            failed_or_last.offered,
            ms(failed_or_last.p99_us),
            failed_or_last.errors,
            failed_or_last.n,
            failed_or_last.retry_later,
            failed_or_last.server_cores,
            failed_or_last.generator_cores
        ),
        None => format!(
            "no rate held. {why}. First step {}/s had p99 {:.0} ms, errors {}/{}, server {:.2} cores{over}",
            failed_or_last.offered,
            ms(failed_or_last.p99_us),
            failed_or_last.errors,
            failed_or_last.n,
            failed_or_last.server_cores
        ),
    }
}

fn cause(id: &str, step: &Step, held: Option<&Step>) -> String {
    if step.server_cores >= 6.5 {
        return cpu_cause(id, step.server_cores);
    }
    let retry_dominated =
        step.errors > 0 && step.retry_later.saturating_mul(100) >= step.errors.saturating_mul(80);
    if retry_dominated && step.server_cores < 4.0 {
        return match id {
            "mixed" => "membership bucket (per-source 32/s; shared membership rate 256/s) after the reload left announces cold".into(),
            "http-announce" | "udp-announce" => "announce token bucket (8192/s)".into(),
            _ => "a token bucket returned retry later".into(),
        };
    }
    if generator_was_the_limit(step, held) {
        let gen = held
            .map(|held| held.generator_cores.max(step.generator_cores))
            .unwrap_or(step.generator_cores);
        return format!(
            "the generator's 4 pinned cores were the limit (generator {gen:.2} cores, server {:.2})",
            step.server_cores
        );
    }
    if id == "torznab-rare" && step.errors > 0 && step.server_cores < 4.0 {
        return "Torznab search queue (concurrency defaults to available parallelism, and the queue is 4× that)".into();
    }
    if step.server_cores >= 4.0 {
        return cpu_cause(id, step.server_cores);
    }
    if step.truncated {
        return "the open loop fell behind and issuing stopped at the overrun deadline".into();
    }
    format!(
        "p99 or errors crossed the sweep line at {:.2} server cores",
        step.server_cores
    )
}

/// Server under half its cores, generator near its 4, and the tail is queue time.
/// A 2 ms slack covers a queue median that lands a few hundred microseconds
/// under half of p99, which is still the generator rather than the server.
fn generator_was_the_limit(step: &Step, held: Option<&Step>) -> bool {
    if step.server_cores >= 4.0 || step.p99_us == 0 {
        return false;
    }
    let gen = held
        .map(|held| held.generator_cores.max(step.generator_cores))
        .unwrap_or(step.generator_cores);
    if gen < 3.5 {
        return false;
    }
    step.generator_limited
        || step.queue_p50_us.saturating_mul(2).saturating_add(2_000) >= step.p99_us
}

fn cpu_cause(id: &str, cores: f64) -> String {
    let why = match id {
        "item-hit-uniform" | "infohash-hit-uniform" => {
            " (FACT 15: uniform keys miss the 256-chunk lookup cache, and each miss re-hashes a 256 KiB chunk)"
        }
        "chunk-whole" => " (full 256 KiB chunks are hashed per request)",
        "torznab-rare" => " (a rare-term search walks up to the 128-chunk budget)",
        _ => "",
    };
    format!("CPU, server {cores:.2} of 8 cores{why}")
}

fn offered_of(id: &str) -> u64 {
    plan::SCENARIOS
        .iter()
        .find(|scenario| scenario.id == id)
        .map(|scenario| scenario.offered_rps)
        .unwrap_or(1)
}

fn ms(us: u64) -> f64 {
    us as f64 / 1000.0
}

pub fn write(args: &Args, catalog: &Catalog, output: &SweepOutput, died: bool) -> Result<u8> {
    fs::create_dir_all(&args.out_dir)?;
    let alive = output.alive && !died;
    let finding = if died && output.finding.is_none() {
        Some("server process had exited when the sweep returned".to_string())
    } else {
        output.finding.clone()
    };
    let doc = SweepDoc {
        schema: 1,
        pass_fail: false,
        label: "capacity sweep",
        commit: git(&["rev-parse", "HEAD"]).trim().to_string(),
        command: std::env::args().collect::<Vec<_>>().join(" "),
        records: catalog.records,
        window_secs: args.sweep_window_secs,
        p99_limit_ms: P99_US / 1000,
        error_limit_percent: ERROR_PERCENT,
        alive_afterwards: alive,
        afterwards: output.afterwards.clone(),
        reload: output.reload_note.clone(),
        finding: finding.clone(),
        series: output.series.iter().map(series_json).collect(),
    };
    fs::write(
        args.out_dir.join("sweep.json"),
        serde_json::to_vec_pretty(&doc)?,
    )?;
    fs::write(
        args.out_dir.join("sweep.md"),
        markdown(args, catalog, output, &finding, alive),
    )?;
    Ok(if alive && finding.is_none() { 0 } else { 1 })
}

fn markdown(
    args: &Args,
    catalog: &Catalog,
    output: &SweepOutput,
    finding: &Option<String>,
    alive: bool,
) -> String {
    let mut md = String::new();
    md.push_str("# Capacity sweep\n\n");
    md.push_str("No pass/fail. This section does not use the thresholds in `thresholds.md` and it does not change the counting run in `result.json`.\n\n");
    md.push_str(&format!(
        "Default index shape, {} records. Each step is an open loop for {} s, starting at that scenario's offered rate and doubling. A step holds while p99 is at most 1 s and errors are at most 1% of issued requests. The row is the last rate that held. Issuing stops {} s after the window so a collapsed step does not wait out a 5 s timeout on every remaining slot.\n\n",
        catalog.records, args.sweep_window_secs, OVERRUN_SECS
    ));
    md.push_str("HTTP and UDP announce are warmed onto the hot path first. Mixed is measured after one reload, so its announces start cold.\n\n");
    md.push_str(&format!("{}\n\n", output.reload_note));
    md.push_str("## Last rate that held\n\n");
    md.push_str("| scenario | offered/s | achieved req/s | p99 ms | errors | server cores | generator cores | what saturated |\n");
    md.push_str("| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for series in &output.series {
        let held = series.steps.iter().rev().find(|step| step.held);
        if let Some(step) = held {
            md.push_str(&format!(
                "| {} | {} | {:.1} | {:.0} | {}/{} | {:.2} | {:.2} | {} |\n",
                series.id,
                step.offered,
                step.achieved_rps,
                ms(step.p99_us),
                step.errors,
                step.n,
                step.server_cores,
                step.generator_cores,
                series.saturated
            ));
        } else {
            md.push_str(&format!(
                "| {} | none |  |  |  |  |  | {} |\n",
                series.id, series.saturated
            ));
        }
    }
    md.push_str("\n## Steps\n\n");
    for series in &output.series {
        md.push_str(&format!("### {}\n\n", series.id));
        md.push_str("| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |\n");
        md.push_str("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n");
        for step in &series.steps {
            md.push_str(&format!(
                "| {} | {:.1} | {:.0} | {}/{} | {} | {:.2} | {:.2} | {} |\n",
                step.offered,
                step.achieved_rps,
                ms(step.p99_us),
                step.errors,
                step.n,
                step.retry_later,
                step.server_cores,
                step.generator_cores,
                if step.held { "yes" } else { "no" }
            ));
            for note in &step.notes {
                md.push_str(&format!("\n- {note}\n"));
            }
        }
        md.push('\n');
    }
    md.push_str("## Afterwards\n\n");
    md.push_str(&format!(
        "Server still answering: {}.\n\n{}\n",
        if alive { "yes" } else { "no" },
        output.afterwards
    ));
    if let Some(finding) = finding {
        md.push_str("\n## Finding\n\n");
        md.push_str(finding);
        md.push('\n');
    } else {
        md.push_str("\nThe server answered an item lookup and a UDP announce after the sweep.\n");
    }
    md.push_str("\nThe full index of 129,357,278 records was not tested.\n");
    md
}

fn series_json(series: &Series) -> SeriesJson {
    let held = series.steps.iter().rev().find(|step| step.held);
    SeriesJson {
        id: series.id.clone(),
        saturated: series.saturated.clone(),
        last_held_offered: held.map(|step| step.offered),
        last_held_rps: held.map(|step| step.achieved_rps),
        last_held_p99_us: held.map(|step| step.p99_us),
        last_held_server_cores: held.map(|step| step.server_cores),
        last_held_generator_cores: held.map(|step| step.generator_cores),
        steps: series.steps.iter().map(step_json).collect(),
    }
}

fn step_json(step: &Step) -> StepJson {
    StepJson {
        offered: step.offered,
        achieved_rps: step.achieved_rps,
        p99_us: step.p99_us,
        n: step.n,
        errors: step.errors,
        retry_later: step.retry_later,
        server_cores: step.server_cores,
        generator_cores: step.generator_cores,
        queue_p50_us: step.queue_p50_us,
        generator_limited: step.generator_limited,
        truncated: step.truncated,
        held: step.held,
        notes: step.notes.clone(),
    }
}

fn git(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .unwrap_or_default()
}

#[derive(Serialize)]
struct SweepDoc {
    schema: u32,
    pass_fail: bool,
    label: &'static str,
    commit: String,
    command: String,
    records: u64,
    window_secs: u64,
    p99_limit_ms: u64,
    error_limit_percent: u64,
    alive_afterwards: bool,
    afterwards: String,
    reload: String,
    finding: Option<String>,
    series: Vec<SeriesJson>,
}

#[derive(Serialize)]
struct SeriesJson {
    id: String,
    saturated: String,
    last_held_offered: Option<u64>,
    last_held_rps: Option<f64>,
    last_held_p99_us: Option<u64>,
    last_held_server_cores: Option<f64>,
    last_held_generator_cores: Option<f64>,
    steps: Vec<StepJson>,
}

#[derive(Serialize)]
struct StepJson {
    offered: u64,
    achieved_rps: f64,
    p99_us: u64,
    n: u64,
    errors: u64,
    retry_later: u64,
    server_cores: f64,
    generator_cores: f64,
    queue_p50_us: u64,
    generator_limited: bool,
    truncated: bool,
    held: bool,
    notes: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(
        held: bool,
        cores: f64,
        gen: f64,
        errors: u64,
        retry: u64,
        p99: u64,
        queue: u64,
    ) -> Step {
        Step {
            offered: 100,
            achieved_rps: 90.0,
            p99_us: p99,
            n: 100,
            errors,
            retry_later: retry,
            server_cores: cores,
            generator_cores: gen,
            queue_p50_us: queue,
            generator_limited: plan::generator_was_limit(queue, p99, cores),
            truncated: false,
            held,
            notes: Vec::new(),
        }
    }

    #[test]
    fn one_percent_errors_still_holds_and_one_over_does_not() {
        let mut ok = Summary {
            n: 100,
            ok: 99,
            errors: 1,
            retry_later: 0,
            retry_later_excused: 0,
            rps: 1.0,
            p50_us: 1,
            p99_us: 1_000_000,
            queue_p50_us: 0,
            span_us: 1,
        };
        assert!(holds(&ok, false));
        ok.errors = 2;
        assert!(!holds(&ok, false));
        ok.errors = 1;
        ok.p99_us = 1_000_001;
        assert!(!holds(&ok, false));
        ok.p99_us = 1_000_000;
        assert!(!holds(&ok, true));
    }

    #[test]
    fn uniform_cpu_names_the_lookup_cache() {
        let held = step(true, 1.0, 0.2, 0, 0, 10_000, 0);
        let mut failed = step(false, 7.5, 1.0, 0, 0, 1_500_000, 100);
        failed.offered = 200;
        let text = saturate("item-hit-uniform", &[held, failed]);
        assert!(text.contains("FACT 15"), "{text}");
        assert!(text.contains("Last held"), "{text}");
        assert!(!text.contains("generator's 4"), "{text}");
    }

    #[test]
    fn generator_cores_are_named_when_the_server_is_idle() {
        let held = step(true, 0.4, 3.8, 0, 0, 20_000, 0);
        let failed = step(false, 0.5, 3.9, 0, 0, 1_200_000, 900_000);
        let text = saturate("chunk-whole", &[held, failed]);
        assert!(text.contains("generator's 4"), "{text}");
    }

    #[test]
    fn chunk_fetch_names_the_generator_when_queue_is_half_the_tail() {
        let mut held = step(true, 1.61, 3.80, 0, 0, 2_604, 0);
        held.offered = 10_240;
        let mut failed = step(false, 3.66, 3.45, 0, 0, 1_507_599, 753_565);
        failed.offered = 20_480;
        failed.generator_limited = false;
        let text = saturate("chunk-whole", &[held, failed]);
        assert!(text.contains("generator's 4"), "{text}");
    }

    #[test]
    fn cold_mixed_names_the_membership_bucket() {
        let held = step(true, 0.2, 0.1, 0, 0, 5_000, 0);
        let failed = step(false, 0.3, 0.2, 8, 8, 4_000, 0);
        let text = saturate("mixed", &[held, failed]);
        assert!(text.contains("membership bucket"), "{text}");
    }
}
