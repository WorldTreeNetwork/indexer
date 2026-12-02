//! Machine-readable result and the short human report.

use std::fs;
use std::process::Command;

use anyhow::Result;
use serde::Serialize;

use crate::abuse::Case;
use crate::cli::Args;
use crate::generate::Catalog;
use crate::plan;
use crate::stats::Summary;

pub struct ReloadRow {
    pub sighup_us: u64,
    pub adopted_us: Option<u64>,
    pub window_end_us: u64,
    pub before_seq: u64,
    pub after_seq: u64,
    pub during: Summary,
    pub passed: bool,
    pub error: Option<String>,
}

pub struct ScenarioRow {
    pub id: String,
    pub offered_rps: u64,
    pub pass_rps: u64,
    pub pass_p99_us: u64,
    pub why: String,
    pub summary: Summary,
    pub server_cores: f64,
    pub generator_cores: f64,
    pub peak_rss_kib: u64,
    pub generator_limited: bool,
    pub passed: bool,
    pub notes: Vec<String>,
    pub reload: Option<ReloadRow>,
}

pub struct RunOutput {
    pub scenarios: Vec<ScenarioRow>,
    pub abuse: Vec<Case>,
    pub stopped_early: Option<String>,
}

impl RunOutput {
    pub fn passed(&self) -> bool {
        self.stopped_early.is_none()
            && self.scenarios.iter().all(scenario_ok)
            && self.abuse.iter().all(|c| c.passed)
    }

    pub fn misses(&self) -> Vec<String> {
        let mut out = Vec::new();
        for row in &self.scenarios {
            if !row.passed {
                out.push(row.id.clone());
            }
            if let Some(reload) = &row.reload {
                if !reload.passed {
                    out.push(format!("{}-reload", row.id));
                }
            }
        }
        for case in &self.abuse {
            if !case.passed {
                out.push(format!("abuse-{}", case.id));
            }
        }
        if let Some(msg) = &self.stopped_early {
            out.push(format!("stopped: {msg}"));
        }
        out
    }
}

fn scenario_ok(row: &ScenarioRow) -> bool {
    let reload_ok = match &row.reload {
        Some(reload) => reload.passed,
        None => row.id != "mixed",
    };
    row.passed && reload_ok
}

pub fn write(args: &Args, catalog: &Catalog, output: &RunOutput) -> Result<()> {
    fs::create_dir_all(&args.out_dir)?;
    let commit = git(&["rev-parse", "HEAD"]);
    let dirty = git(&["status", "--porcelain"]);
    let doc = Doc {
        schema: 1,
        passed: output.passed(),
        misses: output.misses(),
        commit: commit.trim().to_string(),
        command: std::env::args().collect::<Vec<_>>().join(" "),
        dirty: dirty
            .lines()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        loop_kind: "open-loop",
        latency: "completion_minus_scheduled",
        machine: machine(),
        cores: Cores {
            server: "0-7",
            generator: "8-11",
            generator_threads: plan::GENERATOR_THREADS,
            server_pinned: plan::SERVER_CPUS.len(),
            generator_pinned: plan::GENERATOR_CPUS.len(),
        },
        seed: catalog.seed,
        default_shape: default_shape(args),
        full_index_records: plan::FULL_INDEX_RECORDS,
        full_index_tested: catalog.records == plan::FULL_INDEX_RECORDS,
        data: data_json(catalog),
        scenarios: output.scenarios.iter().map(scenario_json).collect(),
        abuse: output.abuse.iter().map(abuse_json).collect(),
        stopped_early: output.stopped_early.clone(),
    };
    let json_path = args.out_dir.join("result.json");
    let md_path = args.out_dir.join("report.md");
    fs::write(&json_path, serde_json::to_string_pretty(&doc)? + "\n")?;
    fs::write(&md_path, human(catalog, output, &doc))?;
    eprintln!(
        "index-load: wrote {} and {}",
        json_path.display(),
        md_path.display()
    );
    Ok(())
}

fn human(catalog: &Catalog, output: &RunOutput, doc: &Doc) -> String {
    let verdict = if output.passed() { "PASS" } else { "FAIL" };
    let per_entry = catalog.pack_bytes as f64 / catalog.stored_entries.max(1) as f64;
    let per_live = catalog.pack_bytes as f64 / catalog.records.max(1) as f64;
    let mut md = String::new();
    md.push_str(&format!("# index-load report\n\nResult: {verdict}\n\n"));
    md.push_str(&format!("Commit under test: `{}`\n\n", doc.commit));
    md.push_str(&format!("Command: `{}`\n\n", doc.command));
    if !doc.dirty.is_empty() {
        md.push_str("Working tree at report time was dirty:\n\n");
        for line in &doc.dirty {
            md.push_str(&format!("- `{line}`\n"));
        }
        md.push('\n');
    }
    md.push_str(&format!(
        "Machine: {} ({}), {} logical CPUs, {:.1} GiB RAM.\n\n",
        doc.machine.model,
        doc.machine.uname,
        doc.machine.logical_cpus,
        doc.machine.mem_kib as f64 / 1024.0 / 1024.0
    ));
    md.push_str("The generator is open-loop. Request i is scheduled at i/offered_rate, every slot is issued, and p99 is completion time minus scheduled time. A closed loop is not used for these figures.\n\n");
    md.push_str("The server was pinned to CPUs 0-7 (8 logical CPUs). The generator was pinned to CPUs 8-11 (4) with 4 tokio worker threads. Generation, before that pin, used every logical CPU. Both share this machine.\n\n");
    let limited: Vec<_> = output
        .scenarios
        .iter()
        .filter(|s| s.generator_limited)
        .map(|s| s.id.as_str())
        .collect();
    if limited.is_empty() {
        md.push_str("The generator was not the limit on any scenario (median scheduled-to-send stayed within half of p99, or the server used at least 4 of its 8 cores).\n\n");
    } else {
        md.push_str(&format!(
            "The generator was the limit on: {}.\n\n",
            limited.join(", ")
        ));
    }
    md.push_str(&format!(
        "Data: {} live records, {} stored entries, {} base segments of up to {} entries, delta {}, successor {} (packed before the mixed window, installed at its midpoint). Chunk size {} bytes, {} chunks in the installed manifest. Seed `{:#x}`. Title length {} bytes. Stored {:.1} B/entry and {:.1} B/live record, beside the short-title spike's {:.0} B/record. Unique tokens make this corpus larger per record than that spike.\n\n",
        catalog.records,
        catalog.stored_entries,
        catalog.base_segments,
        catalog.segment_entries,
        catalog.delta_records,
        catalog.successor_records,
        catalog.chunk_size,
        catalog.chunks.len(),
        catalog.seed,
        catalog.title_bytes,
        per_entry,
        per_live,
        plan::SPIKE_BYTES_PER_RECORD
    ));
    if doc.full_index_tested {
        md.push_str("The full index of 129,357,278 records was tested.\n\n");
    } else {
        md.push_str("The full index of 129,357,278 records was not tested.\n\n");
    }
    if doc.default_shape {
        md.push_str("This run used the default counting shape from `docs/load/thresholds.md`. The 20,000,000-record setting was not run.\n\n");
    } else {
        md.push_str("This run did not use the default counting shape. It is not the frozen counting result.\n\n");
    }
    md.push_str("Thresholds below are the bars frozen in `docs/load/thresholds.md` before the counting run. This command does not edit that file.\n\n");
    md.push_str("Peak RSS is the highest VmRSS sample of the server, taken every 200 ms during that scenario. The process stays up, so a later scenario starts from memory earlier ones already hold.\n\n");
    md.push_str("| scenario | offered | req/s | p50 ms | p99 ms | errors | server cores | peak RSS MiB | pass |\n");
    md.push_str("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for row in &output.scenarios {
        md.push_str(&format!(
            "| {} | {} | {:.1} | {:.2} | {:.2} | {} | {:.2} | {:.1} | {} |\n",
            row.id,
            row.offered_rps,
            row.summary.rps,
            row.summary.p50_us as f64 / 1000.0,
            row.summary.p99_us as f64 / 1000.0,
            row.summary.errors,
            row.server_cores,
            row.peak_rss_kib as f64 / 1024.0,
            if row.passed { "pass" } else { "FAIL" }
        ));
    }
    md.push_str("\nGenerator CPU and scheduled-to-send p50:\n\n");
    for row in &output.scenarios {
        md.push_str(&format!(
            "- {}: generator {:.2} cores, queue p50 {:.2} ms, generator-limited {}\n",
            row.id,
            row.generator_cores,
            row.summary.queue_p50_us as f64 / 1000.0,
            row.generator_limited
        ));
        for note in &row.notes {
            md.push_str(&format!("  - {note}\n"));
        }
    }
    md.push_str("\n## Reload\n\n");
    md.push_str("The successor pack is written before the mixed window. At the midpoint the harness installs it and sends SIGHUP. `retry later` inside the reload window is reported and is not an error. The window is from SIGHUP until the new sequence is visible, and at least one second.\n\n");
    md.push_str(plan::RELOAD_WHY);
    md.push_str("\n\n");
    if let Some(row) = output.scenarios.iter().find(|s| s.id == "mixed") {
        if let Some(reload) = &row.reload {
            let adopt = reload
                .adopted_us
                .map(|us| {
                    format!(
                        "{:.0} ms",
                        (us.saturating_sub(reload.sighup_us)) as f64 / 1000.0
                    )
                })
                .unwrap_or_else(|| "not adopted".into());
            md.push_str(&format!(
                "Sequence {} → {}. Adoption took {adopt}. During the window: n {}, errors {}, excused retry-later {}, p99 {:.2} ms. Reload bar 500 ms: {}.\n\n",
                reload.before_seq,
                reload.after_seq,
                reload.during.n,
                reload.during.errors,
                reload.during.retry_later_excused,
                reload.during.p99_us as f64 / 1000.0,
                if reload.passed { "pass" } else { "FAIL" }
            ));
            if let Some(err) = &reload.error {
                md.push_str(&format!("Reload error: {err}\n\n"));
            }
            md.push_str(&format!(
                "Whole mixed window p99 was {:.2} ms (bar 150 ms), which includes the reload.\n\n",
                row.summary.p99_us as f64 / 1000.0
            ));
        } else {
            md.push_str("The mixed scenario did not record a reload.\n\n");
        }
    }
    md.push_str("## Abuse\n\n");
    md.push_str("Pass/fail. RSS is the server process before and after the case. Growth is the larger of the VmRSS rise and the VmHWM rise.\n\n");
    md.push_str("| case | rss before MiB | rss after MiB | growth MiB | bound MiB | pass |\n");
    md.push_str("| --- | ---: | ---: | ---: | ---: | --- |\n");
    for case in &output.abuse {
        let growth =
            case.rss_after_kib
                .saturating_sub(case.rss_before_kib)
                .max(case.hwm_after_kib.saturating_sub(case.hwm_before_kib)) as f64
                / 1024.0;
        md.push_str(&format!(
            "| {} | {:.1} | {:.1} | {:.1} | {:.0} | {} |\n",
            case.id,
            case.rss_before_kib as f64 / 1024.0,
            case.rss_after_kib as f64 / 1024.0,
            growth,
            case.bound_kib as f64 / 1024.0,
            if case.passed { "pass" } else { "FAIL" }
        ));
        if !case.note.is_empty() {
            md.push_str(&format!("\n{}: {}\n", case.id, case.note));
        }
    }
    md.push('\n');
    if output.misses().is_empty() {
        md.push_str("No threshold was missed.\n");
    } else {
        md.push_str("Missed:\n\n");
        for miss in output.misses() {
            md.push_str(&format!("- {miss}\n"));
        }
    }
    if let Some(msg) = &output.stopped_early {
        md.push_str(&format!("\nStopped early: {msg}\n"));
    }
    md
}

fn default_shape(args: &Args) -> bool {
    args.records == plan::DEFAULT_RECORDS
        && args.segment_entries == plan::DEFAULT_SEGMENT_ENTRIES
        && args.delta_records == plan::DEFAULT_DELTA
        && args.successor_records == plan::DEFAULT_SUCCESSOR
        && args.window_secs == plan::DEFAULT_WINDOW_SECS
        && args.seed == plan::DEFAULT_SEED
        && args.abuse_idle == plan::ABUSE_IDLE
        && args.abuse_slow == plan::ABUSE_SLOW
        && args.abuse_flood == plan::ABUSE_FLOOD
        && args.abuse_udp == plan::ABUSE_UDP
        && args.abuse_hold_secs == plan::ABUSE_HOLD_SECS
}

fn data_json(catalog: &Catalog) -> DataJson {
    DataJson {
        records: catalog.records,
        delta_records: catalog.delta_records,
        successor_records: catalog.successor_records,
        segment_entries: catalog.segment_entries,
        base_segments: catalog.base_segments,
        chunk_size: catalog.chunk_size,
        chunks: catalog.chunks.len(),
        pack_bytes: catalog.pack_bytes,
        stored_entries: catalog.stored_entries,
        bytes_per_entry: catalog.pack_bytes as f64 / catalog.stored_entries.max(1) as f64,
        bytes_per_live_record: catalog.pack_bytes as f64 / catalog.records.max(1) as f64,
        spike_bytes_per_record: plan::SPIKE_BYTES_PER_RECORD,
        title_bytes: catalog.title_bytes,
        sequence: catalog.sequence,
        successor_sequence: catalog.successor_sequence,
        publisher_key_hex: catalog.key_hex.clone(),
        test_key: true,
    }
}

fn scenario_json(row: &ScenarioRow) -> ScenarioJson {
    ScenarioJson {
        id: row.id.clone(),
        offered_rps: row.offered_rps,
        pass_rps: row.pass_rps,
        pass_p99_ms: row.pass_p99_us / 1000,
        why: row.why.clone(),
        req_per_s: row.summary.rps,
        p50_ms: row.summary.p50_us as f64 / 1000.0,
        p99_ms: row.summary.p99_us as f64 / 1000.0,
        errors: row.summary.errors,
        ok: row.summary.ok,
        n: row.summary.n,
        retry_later: row.summary.retry_later,
        retry_later_excused: row.summary.retry_later_excused,
        queue_p50_ms: row.summary.queue_p50_us as f64 / 1000.0,
        server_cores: row.server_cores,
        generator_cores: row.generator_cores,
        peak_rss_kib: row.peak_rss_kib,
        generator_limited: row.generator_limited,
        passed: row.passed,
        notes: row.notes.clone(),
        reload: row.reload.as_ref().map(|r| ReloadJson {
            sighup_us: r.sighup_us,
            adopted_us: r.adopted_us,
            window_end_us: r.window_end_us,
            before_seq: r.before_seq,
            after_seq: r.after_seq,
            during_n: r.during.n,
            during_errors: r.during.errors,
            during_p99_ms: r.during.p99_us as f64 / 1000.0,
            during_retry_later_excused: r.during.retry_later_excused,
            passed: r.passed,
            error: r.error.clone(),
        }),
    }
}

fn abuse_json(case: &Case) -> AbuseJson {
    AbuseJson {
        id: case.id.clone(),
        passed: case.passed,
        rss_before_kib: case.rss_before_kib,
        rss_after_kib: case.rss_after_kib,
        hwm_before_kib: case.hwm_before_kib,
        hwm_after_kib: case.hwm_after_kib,
        bound_kib: case.bound_kib,
        note: case.note.clone(),
    }
}

fn machine() -> Machine {
    let model = fs::read_to_string("/proc/cpuinfo")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .and_then(|l| l.split(':').nth(1))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".into());
    let mem_kib = fs::read_to_string("/proc/meminfo")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|l| l.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let uname = Command::new("uname")
        .args(["-srm"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default()
        .trim()
        .to_string();
    Machine {
        model,
        logical_cpus: crate::procinfo::logical_cpus(),
        mem_kib,
        uname,
    }
}

fn git(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default()
}

#[derive(Serialize)]
struct Doc {
    schema: u32,
    passed: bool,
    misses: Vec<String>,
    commit: String,
    command: String,
    dirty: Vec<String>,
    #[serde(rename = "loop")]
    loop_kind: &'static str,
    latency: &'static str,
    machine: Machine,
    cores: Cores,
    seed: u64,
    default_shape: bool,
    full_index_records: u64,
    full_index_tested: bool,
    data: DataJson,
    scenarios: Vec<ScenarioJson>,
    abuse: Vec<AbuseJson>,
    stopped_early: Option<String>,
}

#[derive(Serialize)]
struct Machine {
    model: String,
    logical_cpus: i64,
    mem_kib: u64,
    uname: String,
}

#[derive(Serialize)]
struct Cores {
    server: &'static str,
    generator: &'static str,
    generator_threads: usize,
    server_pinned: usize,
    generator_pinned: usize,
}

#[derive(Serialize)]
struct DataJson {
    records: u64,
    delta_records: u64,
    successor_records: u64,
    segment_entries: u64,
    base_segments: u32,
    chunk_size: u32,
    chunks: usize,
    pack_bytes: u64,
    stored_entries: u64,
    bytes_per_entry: f64,
    bytes_per_live_record: f64,
    spike_bytes_per_record: f64,
    title_bytes: usize,
    sequence: u64,
    successor_sequence: u64,
    publisher_key_hex: String,
    test_key: bool,
}

#[derive(Serialize)]
struct ScenarioJson {
    id: String,
    offered_rps: u64,
    pass_rps: u64,
    pass_p99_ms: u64,
    why: String,
    req_per_s: f64,
    p50_ms: f64,
    p99_ms: f64,
    errors: u64,
    ok: u64,
    n: u64,
    retry_later: u64,
    retry_later_excused: u64,
    queue_p50_ms: f64,
    server_cores: f64,
    generator_cores: f64,
    peak_rss_kib: u64,
    generator_limited: bool,
    passed: bool,
    notes: Vec<String>,
    reload: Option<ReloadJson>,
}

#[derive(Serialize)]
struct ReloadJson {
    sighup_us: u64,
    adopted_us: Option<u64>,
    window_end_us: u64,
    before_seq: u64,
    after_seq: u64,
    during_n: u64,
    during_errors: u64,
    during_p99_ms: f64,
    during_retry_later_excused: u64,
    passed: bool,
    error: Option<String>,
}

#[derive(Serialize)]
struct AbuseJson {
    id: String,
    passed: bool,
    rss_before_kib: u64,
    rss_after_kib: u64,
    hwm_before_kib: u64,
    hwm_after_kib: u64,
    bound_kib: u64,
    note: String,
}
