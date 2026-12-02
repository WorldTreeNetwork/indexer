//! Fixed-rate open loop. Slot i is due at i/rate. Late slots are still sent.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use tokio::net::UdpSocket;
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinSet;
use tokio::time::{timeout, Instant};

use crate::catalog::{self, percent};
use crate::generate::{self, Catalog};
use crate::plan;
use crate::server;
use crate::stats::{Outcome, Sample};

const PEER_ID: &[u8; 20] = b"-IL0001-loadharness!";
const MAGIC: u64 = 0x0417_2710_1980;

#[derive(Clone, Copy)]
enum Kind {
    ItemHitUniform,
    ItemHitSkewed,
    ItemMiss,
    InfohashHitUniform,
    InfohashHitSkewed,
    InfohashMiss,
    ChunkWhole,
    ChunkRange,
    Manifest,
    TorznabCommon,
    TorznabRare,
    HttpAnnounce,
    HttpScrape,
    UdpAnnounce,
}

pub struct ReloadSpec {
    pub data: std::path::PathBuf,
    pub pid: u32,
    pub expect_seq: u64,
}

#[derive(Clone, Debug)]
pub struct ReloadMark {
    pub sighup_us: u64,
    pub adopted_us: Option<u64>,
    pub before_seq: u64,
    pub after_seq: u64,
    pub error: Option<String>,
}

pub struct DriveOut {
    pub samples: Vec<Sample>,
    pub notes: Vec<String>,
    pub reload: Option<ReloadMark>,
    /// True when issuing stopped at the overrun deadline with slots left.
    pub truncated: bool,
}

/// What one probe saw. `detail` is the status line or the server's reply.
pub struct ProbeReply {
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone)]
pub struct Ctx {
    pub http: reqwest::Client,
    pub base: String,
    pub udp: UdpClient,
    pub cat: Arc<Catalog>,
    pub seed: u64,
}

pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .pool_max_idle_per_host(plan::WORKERS)
        .timeout(Duration::from_secs(plan::REQUEST_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(2))
        .tcp_nodelay(true)
        .http1_only()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("index-load")
        .build()?)
}

#[derive(Clone)]
pub struct UdpClient {
    sock: Arc<UdpSocket>,
    pending: Arc<Mutex<HashMap<u32, oneshot::Sender<Vec<u8>>>>>,
    next: Arc<AtomicU32>,
}

impl UdpClient {
    pub async fn bind(dest: SocketAddr) -> Result<Self> {
        let sock = UdpSocket::bind("127.0.0.1:0")
            .await
            .context("binding udp")?;
        sock.connect(dest).await.context("connecting udp")?;
        let sock = Arc::new(sock);
        let pending = Arc::new(Mutex::new(HashMap::<u32, oneshot::Sender<Vec<u8>>>::new()));
        let recv_sock = Arc::clone(&sock);
        let recv_pending = Arc::clone(&pending);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            loop {
                let n = match recv_sock.recv(&mut buf).await {
                    Ok(n) => n,
                    Err(_) => break,
                };
                if n < 8 {
                    continue;
                }
                let txn = u32::from_be_bytes(buf[4..8].try_into().unwrap());
                if let Some(tx) = recv_pending.lock().await.remove(&txn) {
                    let _ = tx.send(buf[..n].to_vec());
                }
            }
        });
        Ok(UdpClient {
            sock,
            pending,
            next: Arc::new(AtomicU32::new(1)),
        })
    }

    fn txn(&self) -> u32 {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        if n == 0 {
            1
        } else {
            n
        }
    }

    async fn roundtrip(&self, packet: &[u8], txn: u32) -> Result<Vec<u8>> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(txn, tx);
        let sent = self.sock.send(packet).await.context("udp send")?;
        if sent != packet.len() {
            bail!("udp send wrote {sent} of {}", packet.len());
        }
        match timeout(Duration::from_secs(plan::REQUEST_TIMEOUT_SECS), rx).await {
            Ok(Ok(buf)) => Ok(buf),
            Ok(Err(_)) => bail!("udp reply dropped"),
            Err(_) => {
                self.pending.lock().await.remove(&txn);
                bail!("udp timeout");
            }
        }
    }
}

pub async fn drive(
    ctx: &Ctx,
    id: &str,
    offered: u64,
    window_secs: u64,
    reload: Option<ReloadSpec>,
    issue_limit: Option<Duration>,
) -> Result<DriveOut> {
    let n = offered
        .checked_mul(window_secs)
        .ok_or_else(|| anyhow!("slot count overflow"))?;
    if n == 0 {
        bail!("no slots");
    }
    let t0 = Instant::now();
    let reload_task = reload.map(|spec| {
        let ctx = ctx.clone();
        tokio::spawn(async move { reload_at_midpoint(ctx, spec, t0, window_secs).await })
    });
    let next = Arc::new(AtomicU64::new(0));
    let mut tasks = JoinSet::new();
    for _ in 0..plan::WORKERS {
        let ctx = ctx.clone();
        let next = Arc::clone(&next);
        let id = id.to_string();
        let limit = issue_limit;
        tasks.spawn(async move { worker(ctx, id, n, offered, t0, next, limit).await });
    }
    let mut samples = Vec::new();
    let mut notes = Vec::new();
    let mut truncated = false;
    while let Some(joined) = tasks.join_next().await {
        let (local, local_notes, local_truncated) = joined.context("load worker panicked")?;
        truncated |= local_truncated;
        samples.extend(local);
        for note in local_notes {
            if notes.len() >= 5 {
                break;
            }
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
    }
    let reload = match reload_task {
        Some(task) => Some(task.await.context("reload task panicked")??),
        None => None,
    };
    Ok(DriveOut {
        samples,
        notes,
        reload,
        truncated,
    })
}

async fn worker(
    ctx: Ctx,
    id: String,
    n: u64,
    offered: u64,
    t0: Instant,
    next: Arc<AtomicU64>,
    issue_limit: Option<Duration>,
) -> (Vec<Sample>, Vec<String>, bool) {
    let mut samples = Vec::new();
    let mut notes = Vec::new();
    let mut truncated = false;
    loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= n {
            break;
        }
        // A sweep step that has already fallen behind must not issue the
        // rest of the backlog. Each of those slots would otherwise sit in a
        // 5 s timeout. Counting runs pass no limit and issue every slot.
        if issue_limit.is_some_and(|limit| t0.elapsed() > limit) {
            truncated = true;
            if notes.len() < 5 {
                notes.push("stopped issuing after the overrun deadline".into());
            }
            break;
        }
        let due = t0 + Duration::from_secs_f64(i as f64 / offered as f64);
        // Sleep leaves a short spin so the slot is issued at its scheduled
        // instant. A timer quantum of about a millisecond would otherwise show
        // up as scheduled-to-send delay on a fast response.
        wait_until(due).await;
        let send = Instant::now();
        let kind = kind_for(&id, i);
        let (outcome, note) = match timeout(
            Duration::from_secs(plan::REQUEST_TIMEOUT_SECS),
            issue(&ctx, kind, i),
        )
        .await
        {
            Ok(pair) => pair,
            Err(_) => (Outcome::Err, Some("timeout".to_string())),
        };
        if let Some(note) = note {
            if notes.len() < 5 {
                notes.push(note);
            }
        }
        let done = Instant::now();
        samples.push(Sample {
            scheduled_us: micros(t0, due),
            send_us: micros(t0, send),
            done_us: micros(t0, done),
            outcome,
        });
    }
    (samples, notes, truncated)
}

fn micros(t0: Instant, t: Instant) -> u64 {
    t.saturating_duration_since(t0).as_micros() as u64
}

async fn wait_until(due: Instant) {
    const LEAD: Duration = Duration::from_millis(2);
    if let Some(early) = due.checked_sub(LEAD) {
        tokio::time::sleep_until(early).await;
    }
    while Instant::now() < due {
        std::hint::spin_loop();
    }
}

pub async fn warmup(ctx: &Ctx) -> Result<()> {
    for index in 0..plan::HOT_ANNOUNCE {
        let hash = catalog::infohash(index);
        let mut done = false;
        let mut last = String::new();
        for _ in 0..8 {
            let (outcome, note) = announce_http(ctx, &hash, true).await;
            if outcome == Outcome::Ok {
                done = true;
                break;
            }
            if let Some(note) = note {
                last = note;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if !done {
            bail!("warmup of infohash {index} failed: {last}");
        }
    }
    Ok(())
}

pub async fn announce_http(ctx: &Ctx, hash: &[u8; 20], started: bool) -> (Outcome, Option<String>) {
    let mut q = format!(
        "info_hash={}&peer_id={}&port=6881&uploaded=0&downloaded=0&left=0&numwant=0&compact=1",
        percent(hash),
        percent(PEER_ID)
    );
    if started {
        q.push_str("&event=started");
    }
    let url = format!("{}/announce?{q}", ctx.base);
    match ctx.http.get(&url).send().await {
        Ok(resp) => classify_tracker(resp, "announce").await,
        Err(err) => (Outcome::Err, Some(format!("announce transport: {err}"))),
    }
}

pub async fn probe_item(ctx: &Ctx, index: u64) -> ProbeReply {
    let id = catalog::identifier(index);
    let url = format!("{}/v1/items/{id}", ctx.base);
    match ctx.http.get(url).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let body = resp.bytes().await.unwrap_or_default();
            let ok = status == 200 && body.windows(id.len()).any(|w| w == id.as_bytes());
            let snippet: String = String::from_utf8_lossy(&body).chars().take(60).collect();
            ProbeReply {
                ok,
                detail: format!("status {status} body {snippet:?}"),
            }
        }
        Err(err) => ProbeReply {
            ok: false,
            detail: format!("transport: {err}"),
        },
    }
}

pub async fn probe_udp(ctx: &Ctx, index: u64) -> ProbeReply {
    let (outcome, note) = udp_announce(ctx, &catalog::infohash(index), 0).await;
    ProbeReply {
        ok: outcome == Outcome::Ok,
        detail: describe_udp(outcome, note),
    }
}

/// Admit `index` on the UDP hot path. `retry later` is the membership bucket
/// refilling, so it is retried for one refill. Any other reply fails at once.
pub async fn admit_udp(ctx: &Ctx, index: u64) -> Result<String, String> {
    let hash = catalog::infohash(index);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2_500);
    let mut tries = 0u32;
    loop {
        tries += 1;
        let (outcome, note) = udp_announce(ctx, &hash, 0).await;
        let detail = describe_udp(outcome, note);
        if outcome == Outcome::Ok {
            return Ok(format!("{detail} on try {tries}"));
        }
        if outcome != Outcome::RetryLater || tokio::time::Instant::now() >= deadline {
            return Err(format!("{detail} on try {tries}"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

pub fn describe_udp(outcome: Outcome, note: Option<String>) -> String {
    note.unwrap_or_else(|| match outcome {
        Outcome::Ok => "action 1".into(),
        Outcome::RetryLater => "retry later".into(),
        Outcome::Err => "udp error".into(),
    })
}

async fn issue(ctx: &Ctx, kind: Kind, slot: u64) -> (Outcome, Option<String>) {
    let n = ctx.cat.records;
    let seed = ctx.seed;
    match kind {
        Kind::ItemHitUniform => {
            item(
                ctx,
                catalog::identifier(catalog::uniform_index(slot, n, seed, 1)),
                true,
            )
            .await
        }
        Kind::ItemHitSkewed => {
            item(
                ctx,
                catalog::identifier(catalog::skewed_index(slot, n, seed, 2)),
                true,
            )
            .await
        }
        Kind::ItemMiss => {
            item(
                ctx,
                catalog::miss_identifier(catalog::uniform_index(slot, n, seed, 3)),
                false,
            )
            .await
        }
        Kind::InfohashHitUniform => {
            infohash(
                ctx,
                catalog::infohash(catalog::uniform_index(slot, n, seed, 4)),
                true,
            )
            .await
        }
        Kind::InfohashHitSkewed => {
            infohash(
                ctx,
                catalog::infohash(catalog::skewed_index(slot, n, seed, 5)),
                true,
            )
            .await
        }
        Kind::InfohashMiss => infohash(ctx, catalog::miss_infohash(slot), false).await,
        Kind::ChunkWhole => chunk(ctx, slot, false).await,
        Kind::ChunkRange => chunk(ctx, slot, true).await,
        Kind::Manifest => {
            let url = format!("{}/manifest", ctx.base);
            status_and_body(ctx, &url, 200, None, None).await
        }
        Kind::TorznabCommon => search(ctx, "mirror", "mirror").await,
        Kind::TorznabRare => {
            let token = catalog::token(catalog::uniform_index(slot, n, seed, 6));
            let needle = token.clone();
            search(ctx, &token, &needle).await
        }
        Kind::HttpAnnounce => {
            let hash = catalog::infohash(slot % plan::HOT_ANNOUNCE);
            announce_http(ctx, &hash, false).await
        }
        Kind::HttpScrape => scrape(ctx, &catalog::infohash(slot % plan::HOT_ANNOUNCE)).await,
        Kind::UdpAnnounce => {
            udp_announce(ctx, &catalog::infohash(slot % plan::HOT_ANNOUNCE), 0).await
        }
    }
}

async fn item(ctx: &Ctx, id: String, hit: bool) -> (Outcome, Option<String>) {
    let url = format!("{}/v1/items/{id}", ctx.base);
    let needle = hit.then_some(id);
    status_and_body(
        ctx,
        &url,
        if hit { 200 } else { 404 },
        needle.as_deref(),
        None,
    )
    .await
}

async fn infohash(ctx: &Ctx, hash: [u8; 20], hit: bool) -> (Outcome, Option<String>) {
    let hex = catalog::hex(&hash);
    let url = format!("{}/v1/infohash/{hex}", ctx.base);
    let needle = if hit { Some(hex.as_str()) } else { None };
    status_and_body(ctx, &url, if hit { 200 } else { 404 }, needle, None).await
}

async fn chunk(ctx: &Ctx, slot: u64, range: bool) -> (Outcome, Option<String>) {
    if ctx.cat.chunks.is_empty() {
        return (Outcome::Err, Some("no chunks".into()));
    }
    let idx = catalog::uniform_index(slot, ctx.cat.chunks.len() as u64, ctx.seed, 7) as usize;
    let root = &ctx.cat.chunks[idx];
    let url = format!("{}/chunks/{root}", ctx.base);
    let want = if range {
        4096
    } else {
        ctx.cat.chunk_size as usize
    };
    let expect = if range { 206 } else { 200 };
    let req = ctx.http.get(&url);
    let req = if range {
        req.header("range", "bytes=4096-8191")
    } else {
        req
    };
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            match resp.bytes().await {
                Ok(body) if status == expect && body.len() == want => (Outcome::Ok, None),
                Ok(body) => (
                    Outcome::Err,
                    Some(format!(
                        "chunk status {status} len {} want {want}",
                        body.len()
                    )),
                ),
                Err(err) => (Outcome::Err, Some(format!("chunk body: {err}"))),
            }
        }
        Err(err) => (Outcome::Err, Some(format!("chunk transport: {err}"))),
    }
}

async fn search(ctx: &Ctx, q: &str, needle: &str) -> (Outcome, Option<String>) {
    let url = format!("{}/api?t=search&q={q}", ctx.base);
    status_and_body(ctx, &url, 200, Some(needle), None).await
}

async fn scrape(ctx: &Ctx, hash: &[u8; 20]) -> (Outcome, Option<String>) {
    let url = format!("{}/scrape?info_hash={}", ctx.base, percent(hash));
    match ctx.http.get(url).send().await {
        Ok(resp) => classify_tracker(resp, "scrape").await,
        Err(err) => (Outcome::Err, Some(format!("scrape transport: {err}"))),
    }
}

async fn status_and_body(
    ctx: &Ctx,
    url: &str,
    expect: u16,
    needle: Option<&str>,
    min_len: Option<usize>,
) -> (Outcome, Option<String>) {
    match ctx.http.get(url).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            match resp.bytes().await {
                Ok(body) => {
                    if status != expect {
                        return (Outcome::Err, Some(format!("status {status} want {expect}")));
                    }
                    if let Some(min) = min_len {
                        if body.len() < min {
                            return (Outcome::Err, Some(format!("short body {}", body.len())));
                        }
                    }
                    if let Some(needle) = needle {
                        if !body.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                            return (Outcome::Err, Some(format!("body missing {needle}")));
                        }
                    }
                    if url.ends_with("/manifest") && body.is_empty() {
                        return (Outcome::Err, Some("empty manifest".into()));
                    }
                    (Outcome::Ok, None)
                }
                Err(err) => (Outcome::Err, Some(format!("body: {err}"))),
            }
        }
        Err(err) => (Outcome::Err, Some(format!("transport: {err}"))),
    }
}

async fn classify_tracker(resp: reqwest::Response, what: &str) -> (Outcome, Option<String>) {
    let status = resp.status().as_u16();
    let body = match resp.bytes().await {
        Ok(body) => body,
        Err(err) => return (Outcome::Err, Some(format!("{what} body: {err}"))),
    };
    if status != 200 {
        return (Outcome::Err, Some(format!("{what} status {status}")));
    }
    if body.windows(14).any(|w| w == b"failure reason") {
        if body.windows(11).any(|w| w == b"retry later") {
            return (Outcome::RetryLater, Some(format!("{what} retry later")));
        }
        let snippet = String::from_utf8_lossy(&body);
        let snippet: String = snippet.chars().take(80).collect();
        return (Outcome::Err, Some(format!("{what} failure: {snippet}")));
    }
    (Outcome::Ok, None)
}

async fn udp_announce(ctx: &Ctx, hash: &[u8; 20], event: u32) -> (Outcome, Option<String>) {
    let txn = ctx.udp.txn();
    let connect = connect_packet(txn);
    let reply = match ctx.udp.roundtrip(&connect, txn).await {
        Ok(buf) => buf,
        Err(err) => return (Outcome::Err, Some(format!("udp connect: {err}"))),
    };
    if udp_action(&reply) != Some(0) || reply.len() < 16 {
        return (
            Outcome::Err,
            Some(format!("udp connect action {:?}", udp_action(&reply))),
        );
    }
    let mut conn = [0u8; 8];
    conn.copy_from_slice(&reply[8..16]);
    let txn = ctx.udp.txn();
    let packet = announce_packet(&conn, txn, hash, event);
    let reply = match ctx.udp.roundtrip(&packet, txn).await {
        Ok(buf) => buf,
        Err(err) => return (Outcome::Err, Some(format!("udp announce: {err}"))),
    };
    classify_udp_reply(&reply)
}

/// Action 3 keeps the server's text, including `retry later` and
/// `Connection ID missmatch`.
pub fn classify_udp_reply(reply: &[u8]) -> (Outcome, Option<String>) {
    match udp_action(reply) {
        Some(1) => (Outcome::Ok, None),
        Some(3) => {
            let msg: String = String::from_utf8_lossy(&reply[8..])
                .chars()
                .take(80)
                .collect();
            if msg.contains("retry later") {
                (Outcome::RetryLater, Some(format!("action 3: {msg}")))
            } else {
                (Outcome::Err, Some(format!("action 3: {msg}")))
            }
        }
        Some(action) => (
            Outcome::Err,
            Some(format!("action {action} ({} bytes)", reply.len())),
        ),
        None => (
            Outcome::Err,
            Some(format!("short reply ({} bytes)", reply.len())),
        ),
    }
}

pub fn connect_packet(txn: u32) -> [u8; 16] {
    let mut packet = [0u8; 16];
    packet[..8].copy_from_slice(&MAGIC.to_be_bytes());
    packet[12..16].copy_from_slice(&txn.to_be_bytes());
    packet
}

pub fn announce_packet(conn: &[u8; 8], txn: u32, hash: &[u8; 20], event: u32) -> [u8; 98] {
    let mut packet = [0u8; 98];
    packet[..8].copy_from_slice(conn);
    packet[8..12].copy_from_slice(&1u32.to_be_bytes());
    packet[12..16].copy_from_slice(&txn.to_be_bytes());
    packet[16..36].copy_from_slice(hash);
    packet[36..56].copy_from_slice(PEER_ID);
    packet[80..84].copy_from_slice(&event.to_be_bytes());
    packet[96..98].copy_from_slice(&6881u16.to_be_bytes());
    packet
}

pub fn udp_action(buf: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(..4)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

fn kind_for(id: &str, slot: u64) -> Kind {
    let name = if id == "mixed" {
        plan::mix_id(slot)
    } else {
        id
    };
    match name {
        "item-hit-uniform" => Kind::ItemHitUniform,
        "item-hit-skewed" => Kind::ItemHitSkewed,
        "item-miss" => Kind::ItemMiss,
        "infohash-hit-uniform" => Kind::InfohashHitUniform,
        "infohash-hit-skewed" => Kind::InfohashHitSkewed,
        "infohash-miss" => Kind::InfohashMiss,
        "chunk-whole" => Kind::ChunkWhole,
        "chunk-range" => Kind::ChunkRange,
        "manifest" => Kind::Manifest,
        "torznab-common" => Kind::TorznabCommon,
        "torznab-rare" => Kind::TorznabRare,
        "http-announce" => Kind::HttpAnnounce,
        "http-scrape" => Kind::HttpScrape,
        "udp-announce" => Kind::UdpAnnounce,
        _ => Kind::ItemHitUniform,
    }
}

async fn reload_at_midpoint(
    ctx: Ctx,
    spec: ReloadSpec,
    t0: Instant,
    window_secs: u64,
) -> Result<ReloadMark> {
    tokio::time::sleep_until(t0 + Duration::from_secs_f64(window_secs as f64 / 2.0)).await;
    let before_seq = read_sequence(&ctx).await.unwrap_or(0);
    let signed = ctx.cat.successor.clone();
    let data = spec.data.clone();
    let install = tokio::task::spawn_blocking(move || {
        let publisher = index_server::store::Publisher::open(&data)?;
        publisher.install(&signed, &generate::verifying_key())?;
        Ok::<(), anyhow::Error>(())
    })
    .await
    .context("install task panicked")?;
    if let Err(err) = install {
        return Ok(ReloadMark {
            sighup_us: micros(t0, Instant::now()),
            adopted_us: None,
            before_seq,
            after_seq: before_seq,
            error: Some(err.to_string()),
        });
    }
    let sighup_at = Instant::now();
    server::sighup(spec.pid)?;
    let sighup_us = micros(t0, sighup_at);
    let deadline = sighup_at + Duration::from_secs(15);
    let mut after_seq = before_seq;
    let mut adopted_us = None;
    while Instant::now() < deadline {
        if let Ok(seq) = read_sequence(&ctx).await {
            after_seq = seq;
            if seq == spec.expect_seq {
                adopted_us = Some(micros(t0, Instant::now()));
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let error = if adopted_us.is_none() {
        Some(format!(
            "sequence stayed {after_seq}, wanted {}",
            spec.expect_seq
        ))
    } else {
        None
    };
    Ok(ReloadMark {
        sighup_us,
        adopted_us,
        before_seq,
        after_seq,
        error,
    })
}

async fn read_sequence(ctx: &Ctx) -> Result<u64> {
    let resp = ctx
        .http
        .get(format!("{}/manifest", ctx.base))
        .send()
        .await?;
    let seq = resp
        .headers()
        .get("x-manifest-sequence")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let _ = resp.bytes().await;
    seq.parse().map_err(|_| anyhow!("sequence header {seq:?}"))
}

/// Send announce packets with a connection id the server did not mint.
pub async fn bad_connection_ids(dest: SocketAddr, n: usize) -> Result<()> {
    let sock = UdpSocket::bind("127.0.0.1:0").await?;
    for i in 0..n {
        let packet = announce_packet(
            &[0xff; 8],
            (i as u32).wrapping_add(1),
            &catalog::miss_infohash(i as u64),
            0,
        );
        sock.send_to(&packet, dest).await?;
    }
    Ok(())
}

pub async fn flood_unknown(ctx: &Ctx, n: u64) -> Result<()> {
    let next = Arc::new(AtomicU64::new(0));
    let mut tasks = JoinSet::new();
    for _ in 0..32 {
        let ctx = ctx.clone();
        let next = Arc::clone(&next);
        tasks.spawn(async move {
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let _ = announce_http(&ctx, &catalog::miss_infohash(i), false).await;
            }
        });
    }
    while tasks.join_next().await.is_some() {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_packet_has_the_bep15_magic() {
        let packet = connect_packet(7);
        assert_eq!(&packet[..8], &MAGIC.to_be_bytes());
        assert_eq!(&packet[8..12], &0u32.to_be_bytes());
        assert_eq!(&packet[12..16], &7u32.to_be_bytes());
    }

    #[test]
    fn udp_reply_keeps_the_server_text() {
        let peers = {
            let mut v = vec![0, 0, 0, 1, 0, 0, 0, 9];
            v.extend_from_slice(&[0; 12]);
            v
        };
        assert_eq!(classify_udp_reply(&peers).0, Outcome::Ok);
        let later = error_reply("retry later");
        assert_eq!(
            classify_udp_reply(&later),
            (Outcome::RetryLater, Some("action 3: retry later".into()))
        );
        let mismatch = error_reply("Connection ID missmatch");
        assert_eq!(
            classify_udp_reply(&mismatch),
            (
                Outcome::Err,
                Some("action 3: Connection ID missmatch".into())
            )
        );
        assert!(classify_udp_reply(&[0, 0, 0]).1.unwrap().contains("short"));
    }

    fn error_reply(msg: &str) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 3, 0, 0, 0, 1];
        v.extend_from_slice(msg.as_bytes());
        v
    }

    #[test]
    fn announce_packet_is_98_bytes_with_port() {
        let hash = catalog::infohash(3);
        let packet = announce_packet(&[9; 8], 4, &hash, 0);
        assert_eq!(packet.len(), 98);
        assert_eq!(u32::from_be_bytes(packet[8..12].try_into().unwrap()), 1);
        assert_eq!(&packet[16..36], &hash);
        assert_eq!(u16::from_be_bytes(packet[96..98].try_into().unwrap()), 6881);
    }
}
