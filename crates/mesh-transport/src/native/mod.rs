//! Native peer: one task owns the mesh and every `Rtc`. QUIC rides the same task's channels.
//!
//! `Rtc` is not `Send`. Call [`run`] from a current-thread runtime or a `LocalSet`.

mod http;
mod quic;
mod webrtc;
mod ws;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use index_format::{ChunkId, SignedManifest, VerifyingKey};
use mesh_core::{MeshConfig, Priority, SessionId};
use tokio::sync::{mpsc, watch};

use crate::capacity::capacity_admitted;
use crate::dial::{DialAction, Dialer, PeerKind, RemoteView, Transport};
use crate::driver::Drive;
use crate::ids::{self, ConnId};
use crate::ADVERTISED_MAX;
use mesh_core::wire::MAX_RECV;

pub use webrtc::RtcEvt;

/// What the process wants, and one chunk it already holds.
pub struct Opts {
    pub server: String,
    pub key: VerifyingKey,
    pub offer: bool,
    /// Inserted after the manifest, so the peer does not GET this chunk.
    pub hold: Option<Vec<u8>>,
    pub want_background: Vec<ChunkId>,
    pub want_urgent: Vec<ChunkId>,
    /// Every manifest chunk at Urgent. `mesh-peer --want all`.
    pub want_all_urgent: bool,
    pub live: Option<Arc<Mutex<Live>>>,
}

#[derive(Clone, Debug, Default)]
pub struct Live {
    pub chunks_up: u64,
    pub chunks_down: u64,
    pub held: Vec<ChunkId>,
    pub peers: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub chunks_up: u64,
    pub chunks_down: u64,
    pub held: Vec<ChunkId>,
}

/// Run until `stop` is set or dropped, or the signalling socket ends.
pub async fn run(opts: Opts, stop: watch::Receiver<bool>) -> anyhow::Result<Report> {
    let peer = Peer::start(opts).await?;
    peer.run(stop).await
}

struct Peer {
    opts: Opts,
    drive: Drive,
    dialer: Option<Dialer>,
    local: Option<ConnId>,
    stun: Vec<String>,
    manifest: [u8; 32],
    roots: Vec<ChunkId>,
    out: mpsc::UnboundedSender<ws::Out>,
    ev: mpsc::UnboundedReceiver<Ev>,
    ev_tx: mpsc::UnboundedSender<Ev>,
    links: HashMap<u64, webrtc::Link>,
    quic: Vec<QuicLink>,
    parked: Vec<Parked>,
    expect: Vec<ExpectFp>,
    dials: Vec<PendingDial>,
    dial_times: VecDeque<Instant>,
    dial_out: BTreeSet<ConnId>,
    quic_id: quic::Identity,
    next_link: u64,
    epoch: Instant,
    last_join: Instant,
    joined: bool,
    http: reqwest::Client,
    fetches: BTreeSet<ChunkId>,
}

struct QuicLink {
    id: u64,
    remote: ConnId,
    session: [u8; 16],
    mesh: Option<SessionId>,
    tx: mpsc::Sender<Vec<u8>>,
}

struct Parked {
    conn: quinn::Connection,
    fp: [u8; 32],
    since: Instant,
}

struct ExpectFp {
    remote: ConnId,
    session: [u8; 16],
    fp: [u8; 32],
}

struct PendingDial {
    remote: ConnId,
    session: [u8; 16],
    addr: SocketAddr,
    fp: [u8; 32],
    since: Instant,
    started: bool,
}

enum Ev {
    Sig(String),
    SigGone,
    Udp {
        link: u64,
        from: SocketAddr,
        bytes: Vec<u8>,
    },
    Parked(quinn::Connection),
    QuicReady {
        id: u64,
        remote: ConnId,
        session: [u8; 16],
        tx: mpsc::Sender<Vec<u8>>,
    },
    QuicFail {
        remote: ConnId,
        session: [u8; 16],
    },
    Frame {
        link: u64,
        body: Result<Vec<u8>, ()>,
    },
    Fetch {
        root: ChunkId,
        cl: Option<u64>,
        body: Result<Vec<u8>, ()>,
    },
}

impl Peer {
    async fn start(opts: Opts) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .context("http client")?;
        let bytes = http::get_capped(
            &http,
            &format!("{}/manifest", opts.server.trim_end_matches('/')),
            8 * 1024 * 1024,
        )
        .await
        .context("manifest")?
        .1
        .map_err(|_| anyhow!("manifest too long"))?;
        let signed = SignedManifest::from_bytes(bytes).map_err(|e| anyhow!("manifest: {e}"))?;
        let manifest = signed.id();
        let mut roots = Vec::new();
        if let Ok(m) = signed.verify(&opts.key) {
            for c in m.chunk_refs() {
                if !roots.contains(&c.root) {
                    roots.push(c.root);
                }
            }
        }
        let epoch = Instant::now();
        let mut drive = Drive::new(MeshConfig::default(), opts.key, ids::random_bytes());
        drive
            .add_manifest(&signed, 0)
            .map_err(|e| anyhow!("add manifest: {e}"))?;
        if let Some(hold) = opts.hold.clone() {
            drive
                .mesh
                .insert_chunk(hold, 0)
                .map_err(|e| anyhow!("hold chunk: {e}"))?;
        }
        for r in &opts.want_background {
            drive
                .mesh
                .want(*r, Priority::Background, 0)
                .map_err(|e| anyhow!("want: {e}"))?;
        }
        for r in &opts.want_urgent {
            drive
                .mesh
                .want(*r, Priority::Urgent, 0)
                .map_err(|e| anyhow!("want: {e}"))?;
        }
        if opts.want_all_urgent {
            for r in &roots {
                drive
                    .mesh
                    .want(*r, Priority::Urgent, 0)
                    .map_err(|e| anyhow!("want: {e}"))?;
            }
        }
        let quic_id = quic::identity()?;

        let (ev_tx, ev) = mpsc::unbounded_channel();
        let (out, out_rx) = mpsc::unbounded_channel();
        let url = ws::mesh_url(&opts.server)?;
        let tx_sig = ev_tx.clone();
        tokio::spawn(async move {
            if ws::run(url, tx_sig.clone(), out_rx).await.is_err() {
                let _ = tx_sig.send(Ev::SigGone);
            }
        });
        let accept = quic_id.endpoint.clone();
        let tx_acc = ev_tx.clone();
        tokio::spawn(async move {
            while let Some(incoming) = accept.accept().await {
                let tx = tx_acc.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        let _ = tx.send(Ev::Parked(conn));
                    }
                });
            }
        });
        Ok(Peer {
            opts,
            drive,
            dialer: None,
            local: None,
            stun: Vec::new(),
            manifest,
            roots,
            out,
            ev,
            ev_tx,
            links: HashMap::new(),
            quic: Vec::new(),
            parked: Vec::new(),
            expect: Vec::new(),
            dials: Vec::new(),
            dial_times: VecDeque::new(),
            dial_out: BTreeSet::new(),
            quic_id,
            next_link: 1,
            epoch,
            last_join: epoch,
            joined: false,
            http,
            fetches: BTreeSet::new(),
        })
    }

    fn now(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    async fn run(mut self, mut stop: watch::Receiver<bool>) -> anyhow::Result<Report> {
        loop {
            if *stop.borrow() {
                break;
            }
            let sleep = tokio::time::sleep(Duration::from_millis(10));
            tokio::pin!(sleep);
            tokio::select! {
                r = stop.changed() => {
                    if r.is_err() || *stop.borrow() {
                        break;
                    }
                }
                ev = self.ev.recv() => {
                    match ev {
                        Some(ev) => self.on_ev(ev)?,
                        None => break,
                    }
                }
                _ = &mut sleep => {}
            }
            self.tick()?;
            if self.ev_tx.is_closed() {
                break;
            }
        }
        Ok(self.report())
    }

    fn on_ev(&mut self, ev: Ev) -> anyhow::Result<()> {
        match ev {
            Ev::Sig(text) => self.on_signal(&text)?,
            Ev::SigGone => return Err(anyhow!("signalling closed")),
            Ev::Udp { link, from, bytes } => self.on_udp(link, from, &bytes)?,
            Ev::Parked(conn) => self.on_parked(conn),
            Ev::QuicReady {
                id,
                remote,
                session,
                tx,
            } => self.on_quic_ready(id, remote, session, tx),
            Ev::QuicFail { remote, session } => self.fail_remote(remote, session, None),
            Ev::Frame { link, body } => self.on_frame(link, body),
            Ev::Fetch { root, cl, body } => {
                self.fetches.remove(&root);
                self.drive.fetch_done(root, cl, body, self.now());
            }
        }
        Ok(())
    }

    fn on_signal(&mut self, text: &str) -> anyhow::Result<()> {
        let v: serde_json::Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => return Ok(()),
        };
        let kind = v.get("t").and_then(|t| t.as_str()).unwrap_or("");
        if let Some(id) = self.local {
            tracing::debug!(%id, t = kind, "mesh");
        }
        match kind {
            "welcome" => {
                let id = v
                    .get("id")
                    .and_then(|s| s.as_str())
                    .and_then(ConnId::parse)
                    .context("welcome id")?;
                self.stun = v
                    .get("stun")
                    .and_then(|s| s.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                self.local = Some(id);
                self.dialer = Some(Dialer::new(id, PeerKind::Native, self.opts.offer));
                self.send_join();
                self.joined = true;
                self.last_join = Instant::now();
            }
            "swarm" => {
                let Some(dialer) = self.dialer.as_mut() else {
                    return Ok(());
                };
                let peers = parse_peers(&v);
                tracing::debug!(peers = peers.len(), "swarm");
                let actions = dialer.on_swarm(&peers);
                self.apply(actions)?;
            }
            "offer" => self.on_offer(&v)?,
            "answer" => self.on_answer(&v)?,
            "ice" => self.on_ice(&v)?,
            "bye" => self.on_bye(&v),
            "error" => {
                let code = v.get("code").and_then(|c| c.as_str()).unwrap_or("");
                tracing::debug!(code, "mesh error");
            }
            _ => {}
        }
        Ok(())
    }

    fn send_join(&self) {
        let msg = serde_json::json!({
            "t": "join",
            "manifests": [ids::encode(&self.manifest)],
            "transports": ["quic", "webrtc"],
        });
        let _ = self.out.send(ws::Out::Text(msg.to_string()));
    }

    fn apply(&mut self, actions: Vec<DialAction>) -> anyhow::Result<()> {
        for a in actions {
            match a {
                DialAction::Offer {
                    to,
                    session,
                    transport,
                } => self.start_offer(to, session, transport)?,
                DialAction::Answer { session, transport } => {
                    // The offer body was handled in on_offer, which sends the
                    // answer. A bare Answer here is not produced without the SDP.
                    let _ = (session, transport);
                }
                DialAction::Bye { session } => {
                    self.send_bye(session);
                    self.drop_signalling(session);
                }
            }
        }
        Ok(())
    }

    fn start_offer(
        &mut self,
        to: ConnId,
        session: [u8; 16],
        transport: Transport,
    ) -> anyhow::Result<()> {
        match transport {
            Transport::Webrtc => {
                let id = self.alloc();
                let link = webrtc::Link::offer(id, to, session, &self.stun, self.ev_tx.clone())?;
                tracing::debug!(remote = %to, "webrtc offer");
                self.links.insert(id, link);
            }
            Transport::Quic => {
                let msg = serde_json::json!({
                    "t": "offer",
                    "to": to.hex(),
                    "session": ids::encode(&session),
                    "transport": "quic",
                    "fingerprint": ids::encode(&self.quic_id.fingerprint),
                    "addr": self.quic_id.advertise.to_string(),
                });
                let _ = self.out.send(ws::Out::Text(msg.to_string()));
                tracing::debug!(remote = %to, "quic offer");
            }
        }
        Ok(())
    }

    fn on_offer(&mut self, v: &serde_json::Value) -> anyhow::Result<()> {
        let Some(dialer) = self.dialer.as_mut() else {
            return Ok(());
        };
        let Some(from) = v
            .get("from")
            .and_then(|s| s.as_str())
            .and_then(ConnId::parse)
        else {
            return Ok(());
        };
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return Ok(());
        };
        let Some(transport) = v
            .get("transport")
            .and_then(|s| s.as_str())
            .and_then(Transport::parse)
        else {
            return Ok(());
        };
        let actions = dialer.on_offer(from, session, transport);
        for a in actions {
            match a {
                DialAction::Bye { session } => {
                    self.send_bye(session);
                    self.drop_signalling(session);
                }
                DialAction::Answer { session, transport } => {
                    self.answer(from, session, transport, v)?;
                }
                DialAction::Offer { .. } => {}
            }
        }
        Ok(())
    }

    fn answer(
        &mut self,
        from: ConnId,
        session: [u8; 16],
        transport: Transport,
        v: &serde_json::Value,
    ) -> anyhow::Result<()> {
        match transport {
            Transport::Webrtc => {
                let Some(sdp) = v.get("sdp").and_then(|s| s.as_str()) else {
                    return Ok(());
                };
                let id = self.alloc();
                let link =
                    webrtc::Link::answer(id, from, session, &self.stun, sdp, self.ev_tx.clone())?;
                let local = link.local_sdp.clone();
                self.links.insert(id, link);
                let msg = serde_json::json!({
                    "t": "answer",
                    "session": ids::encode(&session),
                    "transport": "webrtc",
                    "sdp": local,
                });
                let _ = self.out.send(ws::Out::Text(msg.to_string()));
                tracing::debug!(remote = %from, "webrtc answer");
            }
            Transport::Quic => {
                let Some(fp) = v
                    .get("fingerprint")
                    .and_then(|s| s.as_str())
                    .and_then(ids::decode::<32>)
                else {
                    return Ok(());
                };
                let Some(addr) = v
                    .get("addr")
                    .and_then(|s| s.as_str())
                    .and_then(|s| s.parse::<SocketAddr>().ok())
                else {
                    return Ok(());
                };
                let msg = serde_json::json!({
                    "t": "answer",
                    "session": ids::encode(&session),
                    "transport": "quic",
                    "fingerprint": ids::encode(&self.quic_id.fingerprint),
                });
                let _ = self.out.send(ws::Out::Text(msg.to_string()));
                self.dials.push(PendingDial {
                    remote: from,
                    session,
                    addr,
                    fp,
                    since: Instant::now(),
                    started: false,
                });
                tracing::debug!(remote = %from, "quic answer");
            }
        }
        Ok(())
    }

    fn on_answer(&mut self, v: &serde_json::Value) -> anyhow::Result<()> {
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return Ok(());
        };
        let transport = v.get("transport").and_then(|s| s.as_str()).unwrap_or("");
        if transport == "webrtc" {
            let Some(sdp) = v.get("sdp").and_then(|s| s.as_str()) else {
                return Ok(());
            };
            if let Some(link) = self.links.values_mut().find(|l| l.session == session) {
                link.accept_answer(sdp)?;
            }
        } else if transport == "quic" {
            let Some(fp) = v
                .get("fingerprint")
                .and_then(|s| s.as_str())
                .and_then(ids::decode::<32>)
            else {
                return Ok(());
            };
            let Some(remote) = v
                .get("from")
                .and_then(|s| s.as_str())
                .and_then(ConnId::parse)
            else {
                return Ok(());
            };
            if let Some(pos) = self.parked.iter().position(|p| p.fp == fp) {
                let parked = self.parked.remove(pos);
                self.spawn_accept(parked.conn, remote, session);
            } else {
                self.expect.push(ExpectFp {
                    remote,
                    session,
                    fp,
                });
            }
        }
        Ok(())
    }

    fn on_ice(&mut self, v: &serde_json::Value) -> anyhow::Result<()> {
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return Ok(());
        };
        let Some(cand) = v.get("candidate").and_then(|s| s.as_str()) else {
            return Ok(());
        };
        if let Some(link) = self.links.values_mut().find(|l| l.session == session) {
            link.add_ice(cand)?;
        }
        Ok(())
    }

    fn on_bye(&mut self, v: &serde_json::Value) {
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return;
        };
        if self.tracking(session) {
            return;
        }
        if let Some(dialer) = self.dialer.as_mut() {
            dialer.on_bye(session);
        }
    }

    fn tracking(&self, session: [u8; 16]) -> bool {
        self.links.values().any(|l| l.session == session)
            || self.quic.iter().any(|q| q.session == session)
            || self.dials.iter().any(|d| d.session == session)
            || self.expect.iter().any(|e| e.session == session)
    }

    fn on_udp(&mut self, link: u64, from: SocketAddr, bytes: &[u8]) -> anyhow::Result<()> {
        let Some(slot) = self.links.get_mut(&link) else {
            return Ok(());
        };
        let evs = slot.feed(from, bytes)?;
        self.handle_rtc(link, evs)
    }

    fn handle_rtc(&mut self, link: u64, evs: Vec<RtcEvt>) -> anyhow::Result<()> {
        for ev in evs {
            match ev {
                RtcEvt::Open => self.consider_open(link)?,
                RtcEvt::Data(bytes) => {
                    if let Some(sid) = self.links.get(&link).and_then(|l| l.mesh) {
                        self.drive.on_message(sid, &bytes, self.now());
                    }
                }
                RtcEvt::Closed => {
                    tracing::debug!(link, "webrtc closed");
                    if let Some(l) = self.links.get(&link) {
                        let remote = l.remote;
                        let session = l.session;
                        let mesh = l.mesh;
                        self.fail_remote(remote, session, mesh);
                        self.links.remove(&link);
                    }
                }
                RtcEvt::Ice(cand) => {
                    if let Some(l) = self.links.get(&link) {
                        if l.sdp_sent {
                            let msg = serde_json::json!({
                                "t": "ice",
                                "session": ids::encode(&l.session),
                                "candidate": cand,
                            });
                            let _ = self.out.send(ws::Out::Text(msg.to_string()));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn consider_open(&mut self, link: u64) -> anyhow::Result<()> {
        let Some(slot) = self.links.get(&link) else {
            return Ok(());
        };
        if slot.mesh.is_some() || slot.channel.is_none() {
            return Ok(());
        }
        if slot.local_sdp.is_empty() || slot.remote_sdp.is_empty() {
            return Ok(());
        }
        let cap = crate::transport_capacity(&slot.local_sdp, &slot.remote_sdp);
        let remote = slot.remote;
        let session = slot.session;
        if !capacity_admitted(cap) {
            self.fail_remote(remote, session, None);
            self.links.remove(&link);
            return Ok(());
        }
        let now = self.now();
        match self.drive.open_session(now, cap) {
            Ok(sid) => {
                if let Some(slot) = self.links.get_mut(&link) {
                    slot.mesh = Some(sid);
                }
                if let Some(d) = self.dialer.as_mut() {
                    d.commit(remote);
                }
                self.send_bye(session);
                tracing::debug!(%remote, cap, "webrtc up");
            }
            Err(_) => {
                self.fail_remote(remote, session, None);
                self.links.remove(&link);
            }
        }
        Ok(())
    }

    fn on_parked(&mut self, conn: quinn::Connection) {
        let Some(fp) = quic::peer_fingerprint(&conn) else {
            conn.close(quinn::VarInt::from_u32(0), b"no cert");
            return;
        };
        if let Some(pos) = self.expect.iter().position(|e| e.fp == fp) {
            let exp = self.expect.remove(pos);
            self.spawn_accept(conn, exp.remote, exp.session);
            return;
        }
        if self.parked.len() >= 8 {
            conn.close(quinn::VarInt::from_u32(0), b"busy");
            return;
        }
        self.parked.push(Parked {
            conn,
            fp,
            since: Instant::now(),
        });
    }

    fn spawn_accept(&mut self, conn: quinn::Connection, remote: ConnId, session: [u8; 16]) {
        let id = self.alloc();
        let tx = self.ev_tx.clone();
        tokio::spawn(async move {
            let streams = tokio::time::timeout(Duration::from_secs(10), conn.accept_bi()).await;
            match streams {
                Ok(Ok((send, recv))) => {
                    let writer = quic::spawn_stream(send, recv, id, frame_tx(tx.clone()));
                    let _ = tx.send(Ev::QuicReady {
                        id,
                        remote,
                        session,
                        tx: writer,
                    });
                }
                _ => {
                    let _ = tx.send(Ev::QuicFail { remote, session });
                }
            }
        });
    }

    fn on_quic_ready(
        &mut self,
        id: u64,
        remote: ConnId,
        session: [u8; 16],
        tx: mpsc::Sender<Vec<u8>>,
    ) {
        self.dial_out.remove(&remote);
        let now = self.now();
        match self.drive.open_session(now, MAX_RECV.min(ADVERTISED_MAX)) {
            Ok(sid) => {
                self.quic.push(QuicLink {
                    id,
                    remote,
                    session,
                    mesh: Some(sid),
                    tx,
                });
                if let Some(d) = self.dialer.as_mut() {
                    d.commit(remote);
                }
                self.send_bye(session);
                tracing::debug!(%remote, "quic up");
            }
            Err(_) => self.fail_remote(remote, session, None),
        }
    }

    fn on_frame(&mut self, link: u64, body: Result<Vec<u8>, ()>) {
        let Some(q) = self.quic.iter().find(|q| q.id == link) else {
            return;
        };
        let remote = q.remote;
        let session = q.session;
        let mesh = q.mesh;
        match body {
            Ok(bytes) => {
                if let Some(sid) = mesh {
                    self.drive.on_message(sid, &bytes, self.now());
                }
            }
            Err(()) => {
                self.fail_remote(remote, session, mesh);
                self.quic.retain(|q| q.id != link);
            }
        }
    }

    fn tick(&mut self) -> anyhow::Result<()> {
        let now = self.now();
        self.drive.tick(now);
        self.pump()?;
        self.poll_webrtc()?;
        self.poll_quic();
        self.poll_dials();
        self.start_fetches();
        if self.joined && self.last_join.elapsed() >= Duration::from_secs(25) {
            self.send_join();
            self.last_join = Instant::now();
        }
        self.publish();
        Ok(())
    }

    fn poll_webrtc(&mut self) -> anyhow::Result<()> {
        let ids: Vec<u64> = self.links.keys().copied().collect();
        for id in ids {
            let (evs, send_sdp) = {
                let Some(link) = self.links.get_mut(&id) else {
                    continue;
                };
                let evs = link.poll()?;
                let send_sdp = link.take_sdp();
                (evs, send_sdp)
            };
            if let Some(sdp) = send_sdp {
                let (to, session) = {
                    let link = self.links.get(&id).unwrap();
                    (link.remote, link.session)
                };
                let msg = serde_json::json!({
                    "t": "offer",
                    "to": to.hex(),
                    "session": ids::encode(&session),
                    "transport": "webrtc",
                    "sdp": sdp,
                });
                let _ = self.out.send(ws::Out::Text(msg.to_string()));
            }
            self.handle_rtc(id, evs)?;
            if let Some(link) = self.links.get(&id) {
                if link.mesh.is_none() && link.born.elapsed() > Duration::from_secs(10) {
                    let remote = link.remote;
                    let session = link.session;
                    self.fail_remote(remote, session, None);
                    self.links.remove(&id);
                }
            }
        }
        Ok(())
    }

    fn poll_quic(&mut self) {
        let mut i = 0;
        while i < self.parked.len() {
            if self.parked[i].since.elapsed() > Duration::from_secs(5) {
                let p = self.parked.remove(i);
                p.conn
                    .close(quinn::VarInt::from_u32(0), b"fingerprint timeout");
            } else {
                i += 1;
            }
        }
    }

    fn poll_dials(&mut self) {
        let now = Instant::now();
        let mut give_up = Vec::new();
        let mut waiting = Vec::new();
        for d in &self.dials {
            if d.since.elapsed() > Duration::from_secs(10) {
                give_up.push((d.remote, d.session));
            } else if !d.started {
                waiting.push((d.remote, d.session, d.addr, d.fp));
            }
        }
        for (remote, session) in give_up {
            self.dial_out.remove(&remote);
            self.fail_remote(remote, session, None);
            self.dials.retain(|d| d.session != session);
        }
        let mut start = Vec::new();
        for (remote, session, addr, fp) in waiting {
            if self.dials.iter().any(|d| d.session == session) && self.allow_dial(remote, now) {
                if let Some(d) = self.dials.iter_mut().find(|d| d.session == session) {
                    d.started = true;
                }
                start.push((remote, session, addr, fp));
            }
        }
        for (remote, session, addr, fp) in start {
            self.spawn_dial(remote, session, addr, fp);
        }
    }

    fn allow_dial(&mut self, remote: ConnId, now: Instant) -> bool {
        if !self.dial_out.insert(remote) {
            return false;
        }
        while self
            .dial_times
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(1))
        {
            self.dial_times.pop_front();
        }
        if self.dial_times.len() >= 4 {
            self.dial_out.remove(&remote);
            return false;
        }
        self.dial_times.push_back(now);
        true
    }

    fn spawn_dial(&mut self, remote: ConnId, session: [u8; 16], addr: SocketAddr, fp: [u8; 32]) {
        let id = self.alloc();
        let tx = self.ev_tx.clone();
        let endpoint = self.quic_id.endpoint.clone();
        let cfg = match self.quic_id.client(fp) {
            Ok(c) => c,
            Err(_) => {
                self.dial_out.remove(&remote);
                let _ = self.ev_tx.send(Ev::QuicFail { remote, session });
                return;
            }
        };
        tokio::spawn(async move {
            let connecting = match endpoint.connect_with(cfg, addr, "mesh") {
                Ok(c) => c,
                Err(_) => {
                    let _ = tx.send(Ev::QuicFail { remote, session });
                    return;
                }
            };
            let conn = match tokio::time::timeout(Duration::from_secs(3), connecting).await {
                Ok(Ok(c)) => c,
                _ => {
                    let _ = tx.send(Ev::QuicFail { remote, session });
                    return;
                }
            };
            let streams = match tokio::time::timeout(Duration::from_secs(10), conn.open_bi()).await
            {
                Ok(Ok(s)) => s,
                _ => {
                    let _ = tx.send(Ev::QuicFail { remote, session });
                    return;
                }
            };
            let (send, recv) = streams;
            let writer = quic::spawn_stream(send, recv, id, frame_tx(tx.clone()));
            let _ = tx.send(Ev::QuicReady {
                id,
                remote,
                session,
                tx: writer,
            });
        });
    }

    fn pump(&mut self) -> anyhow::Result<()> {
        let now = self.now();
        let mut limits = BTreeMap::<SessionId, usize>::new();
        for sid in self.drive.mesh.sessions_with_output() {
            if let Some(limit) = self.drive.mesh.send_limit(sid) {
                limits.insert(sid, limit);
            }
        }
        let mut ready = BTreeSet::new();
        for link in self.links.values_mut() {
            if let Some(sid) = link.mesh {
                if let Some(limit) = limits.get(&sid) {
                    if link.can_send(*limit) {
                        ready.insert(sid);
                    }
                }
            }
        }
        let quic_ready: BTreeSet<SessionId> = self
            .quic
            .iter()
            .filter(|q| q.tx.capacity() > 0)
            .filter_map(|q| q.mesh)
            .collect();
        let drive = &mut self.drive;
        let links = &mut self.links;
        let quic_links = &self.quic;
        let mut rtc_evs: Vec<(u64, Vec<RtcEvt>)> = Vec::new();
        drive.pump(
            now,
            |sid, _limit| ready.contains(&sid) || quic_ready.contains(&sid),
            |sid, bytes| {
                if let Some(l) = links.values_mut().find(|l| l.mesh == Some(sid)) {
                    let id = l.id;
                    return match l.write(bytes) {
                        Ok(evs) => {
                            rtc_evs.push((id, evs));
                            Ok(())
                        }
                        Err(()) => {
                            tracing::debug!(sid = %sid, "webrtc write refused");
                            Err(())
                        }
                    };
                }
                if let Some(q) = quic_links.iter().find(|q| q.mesh == Some(sid)) {
                    let frame = quic::encode(bytes);
                    return q.tx.try_send(frame).map(|_| ()).map_err(|_| ());
                }
                Err(())
            },
        );
        for (id, evs) in rtc_evs {
            self.handle_rtc(id, evs)?;
        }
        self.reap_closed();
        Ok(())
    }

    fn reap_closed(&mut self) {
        let gone: Vec<u64> = self
            .links
            .iter()
            .filter_map(|(id, l)| match l.mesh {
                Some(sid) if self.drive.mesh.session_stats(sid).is_none() => Some(*id),
                _ => None,
            })
            .collect();
        for id in gone {
            if let Some(l) = self.links.remove(&id) {
                if let Some(d) = self.dialer.as_mut() {
                    d.forget(l.remote);
                }
            }
        }
        let qgone: Vec<u64> = self
            .quic
            .iter()
            .filter_map(|q| match q.mesh {
                Some(sid) if self.drive.mesh.session_stats(sid).is_none() => Some(q.id),
                _ => None,
            })
            .collect();
        for id in qgone {
            if let Some(q) = self.quic.iter().find(|q| q.id == id) {
                let remote = q.remote;
                if let Some(d) = self.dialer.as_mut() {
                    d.forget(remote);
                }
            }
            self.quic.retain(|q| q.id != id);
        }
    }

    fn start_fetches(&mut self) {
        let roots = self.drive.take_fetches();
        let cap = self.drive.chunk_size().max(1) as usize;
        for root in roots {
            if !self.fetches.insert(root) {
                continue;
            }
            let url = format!(
                "{}/chunks/{}",
                self.opts.server.trim_end_matches('/'),
                root.to_hex()
            );
            let http = self.http.clone();
            let tx = self.ev_tx.clone();
            tokio::spawn(async move {
                let result = http::get_capped(&http, &url, cap.saturating_add(1)).await;
                let (cl, body) = match result {
                    Ok((cl, Ok(bytes))) if bytes.len() <= cap => (cl, Ok(bytes)),
                    Ok((cl, _)) => (cl, Err(())),
                    Err(_) => (None, Err(())),
                };
                let _ = tx.send(Ev::Fetch { root, cl, body });
            });
        }
    }

    fn fail_remote(&mut self, remote: ConnId, session: [u8; 16], mesh: Option<SessionId>) {
        if let Some(sid) = mesh {
            self.drive.close_transport(sid, self.now());
        }
        if let Some(d) = self.dialer.as_mut() {
            d.forget(remote);
        }
        self.send_bye(session);
        self.dial_out.remove(&remote);
    }

    fn drop_signalling(&mut self, session: [u8; 16]) {
        let ids: Vec<u64> = self
            .links
            .iter()
            .filter(|(_, l)| l.session == session && l.mesh.is_none())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.links.remove(&id);
        }
        self.dials.retain(|d| d.session != session);
        self.expect.retain(|e| e.session != session);
    }

    fn send_bye(&self, session: [u8; 16]) {
        let msg = serde_json::json!({
            "t": "bye",
            "session": ids::encode(&session),
        });
        let _ = self.out.send(ws::Out::Text(msg.to_string()));
    }

    fn alloc(&mut self) -> u64 {
        let id = self.next_link;
        self.next_link = self.next_link.wrapping_add(1);
        id
    }

    fn publish(&self) {
        let Some(slot) = &self.opts.live else {
            return;
        };
        let totals = self.drive.mesh.totals();
        let held: Vec<ChunkId> = self
            .roots
            .iter()
            .copied()
            .filter(|r| self.drive.mesh.holds(r))
            .collect();
        let peers = self.links.values().filter(|l| l.mesh.is_some()).count()
            + self.quic.iter().filter(|q| q.mesh.is_some()).count();
        if let Ok(mut g) = slot.lock() {
            *g = Live {
                chunks_up: totals.chunks_up,
                chunks_down: totals.chunks_down,
                held,
                peers,
            };
        }
    }

    fn report(&self) -> Report {
        let totals = self.drive.mesh.totals();
        Report {
            chunks_up: totals.chunks_up,
            chunks_down: totals.chunks_down,
            held: self
                .roots
                .iter()
                .copied()
                .filter(|r| self.drive.mesh.holds(r))
                .collect(),
        }
    }
}

fn parse_peers(v: &serde_json::Value) -> Vec<RemoteView> {
    let Some(peers) = v.get("peers").and_then(|p| p.as_array()) else {
        return Vec::new();
    };
    peers
        .iter()
        .filter_map(|p| {
            let id = ConnId::parse(p.get("id")?.as_str()?)?;
            let transports = p
                .get("transports")
                .and_then(|t| t.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect::<BTreeSet<_>>()
                })
                .unwrap_or_default();
            Some(RemoteView { id, transports })
        })
        .collect()
}

fn frame_tx(tx: mpsc::UnboundedSender<Ev>) -> mpsc::UnboundedSender<(u64, Result<Vec<u8>, ()>)> {
    let (f_tx, mut f_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some((link, body)) = f_rx.recv().await {
            if tx.send(Ev::Frame { link, body }).is_err() {
                break;
            }
        }
    });
    f_tx
}
