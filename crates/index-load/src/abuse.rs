//! Pass/fail abuse. Memory must stay bounded and a good request must still succeed.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::drive::{self, Ctx};
use crate::plan;
use crate::procinfo::{self, Sample};

pub struct Case {
    pub id: String,
    pub passed: bool,
    pub rss_before_kib: u64,
    pub rss_after_kib: u64,
    pub hwm_before_kib: u64,
    pub hwm_after_kib: u64,
    pub bound_kib: u64,
    pub note: String,
}

pub struct AbusePlan {
    pub http: SocketAddr,
    pub udp: SocketAddr,
    pub idle: usize,
    pub slow: usize,
    pub flood: usize,
    pub udp_bad: usize,
    pub hold: Duration,
}

pub async fn run_all(ctx: &Ctx, pid: u32, plan: AbusePlan) -> Vec<Case> {
    let AbusePlan {
        http,
        udp,
        idle,
        slow,
        flood,
        udp_bad,
        hold,
    } = plan;
    let mut out = Vec::new();
    out.push(
        case(
            ctx,
            pid,
            "idle",
            plan::ABUSE_RSS_CONN_KIB,
            false,
            move || hold_conns(http, idle, hold, false),
        )
        .await,
    );
    out.push(
        case(
            ctx,
            pid,
            "slow",
            plan::ABUSE_RSS_CONN_KIB,
            false,
            move || hold_conns(http, slow, hold, true),
        )
        .await,
    );
    out.push(
        case(
            ctx,
            pid,
            "oversized",
            plan::ABUSE_RSS_SMALL_KIB,
            false,
            move || oversized(http),
        )
        .await,
    );
    out.push(flood_case(ctx, pid, flood).await);
    out.push(udp_case(ctx, pid, udp, udp_bad).await);
    out
}

async fn case<F>(ctx: &Ctx, pid: u32, id: &str, bound: u64, udp_probe: bool, body: F) -> Case
where
    F: FnOnce() -> Result<()> + Send + 'static,
{
    let before = match procinfo::sample(pid) {
        Ok(s) => s,
        Err(err) => return fail(id, bound, &err.to_string()),
    };
    let body_result = tokio::task::spawn_blocking(body).await;
    let after = procinfo::sample(pid).ok();
    let good = drive::probe_item(ctx, 0).await && (!udp_probe || drive::probe_udp(ctx, 0).await);
    finish(
        id,
        bound,
        before,
        after,
        good,
        body_result.ok().and_then(|r| r.err()),
    )
}

async fn flood_case(ctx: &Ctx, pid: u32, n: usize) -> Case {
    let before = match procinfo::sample(pid) {
        Ok(s) => s,
        Err(err) => return fail("flood", plan::ABUSE_RSS_CONN_KIB, &err.to_string()),
    };
    let flood = drive::flood_unknown(ctx, n as u64).await;
    let after = procinfo::sample(pid).ok();
    let good = drive::probe_item(ctx, 0).await;
    finish(
        "flood",
        plan::ABUSE_RSS_CONN_KIB,
        before,
        after,
        good,
        flood.err(),
    )
}

async fn udp_case(ctx: &Ctx, pid: u32, dest: SocketAddr, n: usize) -> Case {
    let before = match procinfo::sample(pid) {
        Ok(s) => s,
        Err(err) => return fail("udp-bad", plan::ABUSE_RSS_SMALL_KIB, &err.to_string()),
    };
    let sent = drive::bad_connection_ids(dest, n).await;
    let after = procinfo::sample(pid).ok();
    let good = drive::probe_item(ctx, 0).await && drive::probe_udp(ctx, 0).await;
    finish(
        "udp-bad",
        plan::ABUSE_RSS_SMALL_KIB,
        before,
        after,
        good,
        sent.err(),
    )
}

fn finish(
    id: &str,
    bound: u64,
    before: Sample,
    after: Option<Sample>,
    good: bool,
    err: Option<anyhow::Error>,
) -> Case {
    let Some(after) = after else {
        return fail(id, bound, "server process disappeared");
    };
    let growth = after
        .rss_kib
        .saturating_sub(before.rss_kib)
        .max(after.hwm_kib.saturating_sub(before.hwm_kib));
    let mut notes = Vec::new();
    if let Some(err) = &err {
        notes.push(format!("setup: {err}"));
    }
    if !good {
        notes.push("good request failed afterwards".into());
    }
    if growth > bound {
        notes.push(format!("rss growth {growth} KiB over bound {bound} KiB"));
    }
    Case {
        id: id.to_string(),
        passed: err.is_none() && good && growth <= bound,
        rss_before_kib: before.rss_kib,
        rss_after_kib: after.rss_kib,
        hwm_before_kib: before.hwm_kib,
        hwm_after_kib: after.hwm_kib,
        bound_kib: bound,
        note: notes.join("; "),
    }
}

fn fail(id: &str, bound: u64, note: &str) -> Case {
    Case {
        id: id.to_string(),
        passed: false,
        rss_before_kib: 0,
        rss_after_kib: 0,
        hwm_before_kib: 0,
        hwm_after_kib: 0,
        bound_kib: bound,
        note: note.to_string(),
    }
}

fn hold_conns(addr: SocketAddr, n: usize, hold: Duration, slow: bool) -> Result<()> {
    let mut conns = Vec::with_capacity(n);
    for _ in 0..n {
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(Duration::from_millis(200)))?;
        if slow {
            let _ = stream.write_all(b"G");
        }
        conns.push(stream);
    }
    let deadline = Instant::now() + hold;
    while Instant::now() < deadline {
        if slow {
            for stream in &mut conns {
                let _ = stream.write_all(b"E");
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

fn oversized(addr: SocketAddr) -> Result<()> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut req = Vec::with_capacity(plan::ABUSE_HEADER_BYTES + 64);
    req.extend_from_slice(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: ");
    req.extend(std::iter::repeat_n(b'A', plan::ABUSE_HEADER_BYTES));
    req.extend_from_slice(b"\r\n\r\n");
    let _ = stream.write_all(&req);
    let mut buf = [0u8; 128];
    let _ = stream.read(&mut buf);
    Ok(())
}
