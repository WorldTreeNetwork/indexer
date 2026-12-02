//! Browser peer. `web-sys` only: this target does not link str0m.
//!
//! An offering browser rewrites `a=max-message-size` in its own offer before
//! `setLocalDescription`. An answering browser applies the offer as received
//! and rewrites its own answer. Capacity is read from the remote description
//! as received. Callbacks push into an inbox so they never borrow the peer.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use index_format::{ChunkId, SignedManifest, VerifyingKey};
use mesh_core::{MeshConfig, Priority, SessionId};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{future_to_promise, spawn_local, JsFuture};
use web_sys::{
    BinaryType, MessageEvent, Request, RequestInit, Response, RtcConfiguration, RtcDataChannel,
    RtcDataChannelEvent, RtcDataChannelInit, RtcDataChannelState, RtcDataChannelType,
    RtcIceCandidateInit, RtcIceGatheringState, RtcIceServer, RtcPeerConnection,
    RtcPeerConnectionIceEvent, RtcSdpType, RtcSessionDescriptionInit, WebSocket, Window,
};

use crate::capacity::capacity_admitted;
use crate::dial::{DialAction, Dialer, PeerKind, RemoteView, Transport};
use crate::driver::Drive;
use crate::ids::{self, ConnId};
use crate::{munge_max_message_size, transport_capacity};

const BUFFER_LIMIT: f64 = 4.0 * 1024.0 * 1024.0;

#[derive(serde::Deserialize)]
struct Cfg {
    server: String,
    key: String,
    #[serde(default = "offer_dial")]
    dial: String,
    #[serde(default, rename = "holdUrl")]
    hold_url: String,
    #[serde(default, rename = "wantBg")]
    want_bg: Vec<String>,
    #[serde(default, rename = "wantUrgent")]
    want_urgent: Vec<String>,
    #[serde(default)]
    report: String,
    #[serde(default)]
    auto: bool,
}

fn offer_dial() -> String {
    "offer".into()
}

#[wasm_bindgen]
pub struct BrowserPeer {
    inner: Rc<RefCell<Inner>>,
}

#[wasm_bindgen]
impl BrowserPeer {
    pub fn stats_json(&self) -> String {
        self.inner.borrow().stats_body()
    }

    /// Want every manifest chunk at Urgent. The demo's fetch button.
    pub fn fetch(&self) {
        self.inner.borrow_mut().want_all = true;
    }

    pub fn lookup(&self, identifier: String) -> js_sys::Promise {
        let server = self.inner.borrow().cfg.server.clone();
        future_to_promise(async move {
            let url = format!("{}/v1/items/{identifier}", server.trim_end_matches('/'));
            let text = http_text(&url).await?;
            Ok(JsValue::from_str(&text))
        })
    }
}

/// Page entry. `config_json` is `{server, key, dial, holdUrl, wantBg, wantUrgent, report, auto}`.
#[wasm_bindgen]
pub fn start(config_json: String) -> Result<BrowserPeer, JsValue> {
    let cfg: Cfg = serde_json::from_str(&config_json)
        .map_err(|e| JsValue::from_str(&format!("config: {e}")))?;
    let inner = Rc::new(RefCell::new(Inner::new(cfg)));
    let tick = Rc::clone(&inner);
    let cb = Closure::wrap(Box::new(move || {
        if let Ok(mut g) = tick.try_borrow_mut() {
            g.tick();
        }
    }) as Box<dyn FnMut()>);
    window()?
        .set_interval_with_callback_and_timeout_and_arguments_0(cb.as_ref().unchecked_ref(), 20)?;
    cb.forget();
    let boot = Rc::clone(&inner);
    spawn_local(async move {
        if let Err(e) = boot_peer(boot).await {
            web_sys::console::error_1(&e);
        }
    });
    Ok(BrowserPeer { inner })
}

async fn boot_peer(inner: Rc<RefCell<Inner>>) -> Result<(), JsValue> {
    let (server, key, hold_url) = {
        let g = inner.borrow();
        (
            g.cfg.server.clone(),
            g.cfg.key.clone(),
            g.cfg.hold_url.clone(),
        )
    };
    let bytes = get_bytes(
        &format!("{}/manifest", server.trim_end_matches('/')),
        8 * 1024 * 1024,
    )
    .await?;
    let hold = if hold_url.is_empty() {
        None
    } else {
        Some(get_bytes(&hold_url, 16 * 1024 * 1024).await?)
    };
    {
        let mut g = inner.borrow_mut();
        g.install(bytes, hold, &key)?;
        g.connect_ws()?;
        g.status = "connecting".into();
    }
    Ok(())
}

struct Inner {
    cfg: Cfg,
    inbox: Rc<Inbox>,
    drive: Option<Drive>,
    dialer: Option<Dialer>,
    local: Option<ConnId>,
    stun: Vec<String>,
    manifest: [u8; 32],
    roots: Vec<ChunkId>,
    links: Vec<Link>,
    ws: Option<WebSocket>,
    status: String,
    up: u64,
    down: u64,
    peers: usize,
    held: Vec<ChunkId>,
    joined: bool,
    last_join: f64,
    wants_done: bool,
    want_all: bool,
    fetches: BTreeSet<ChunkId>,
    last_report: f64,
    last: String,
}

struct Link {
    remote: ConnId,
    session: [u8; 16],
    pc: RtcPeerConnection,
    dc: Option<RtcDataChannel>,
    local_sdp: String,
    remote_sdp: String,
    mesh: Option<SessionId>,
    born: f64,
    sdp_sent: bool,
    open: bool,
    remote_ice: Vec<String>,
    local_ice: Vec<String>,
}

struct Inbox {
    q: RefCell<Vec<In>>,
}

impl Inbox {
    fn push(&self, ev: In) {
        self.q.borrow_mut().push(ev);
    }
    fn take(&self) -> Vec<In> {
        std::mem::take(&mut *self.q.borrow_mut())
    }
}

enum In {
    Ws(String),
    WsGone,
    LocalSdp {
        session: [u8; 16],
        sdp: String,
    },
    AnswerSdp {
        session: [u8; 16],
        sdp: String,
    },
    RemoteSet {
        session: [u8; 16],
    },
    Ice {
        session: [u8; 16],
        cand: String,
    },
    Open {
        session: [u8; 16],
    },
    Data {
        session: [u8; 16],
        bytes: Vec<u8>,
    },
    Closed {
        session: [u8; 16],
    },
    Dc {
        session: [u8; 16],
        dc: RtcDataChannel,
    },
    Fetch {
        root: ChunkId,
        body: Result<Vec<u8>, ()>,
    },
    SdpFail {
        session: [u8; 16],
    },
}

impl Inner {
    fn new(cfg: Cfg) -> Self {
        Inner {
            cfg,
            inbox: Rc::new(Inbox {
                q: RefCell::new(Vec::new()),
            }),
            drive: None,
            dialer: None,
            local: None,
            stun: Vec::new(),
            manifest: [0; 32],
            roots: Vec::new(),
            links: Vec::new(),
            ws: None,
            status: "booting".into(),
            up: 0,
            down: 0,
            peers: 0,
            held: Vec::new(),
            joined: false,
            last_join: 0.0,
            wants_done: false,
            want_all: false,
            fetches: BTreeSet::new(),
            last_report: 0.0,
            last: String::new(),
        }
    }

    fn install(
        &mut self,
        bytes: Vec<u8>,
        hold: Option<Vec<u8>>,
        key_hex: &str,
    ) -> Result<(), JsValue> {
        let key = parse_key(key_hex)?;
        let signed = SignedManifest::from_bytes(bytes)
            .map_err(|e| JsValue::from_str(&format!("manifest: {e}")))?;
        self.manifest = signed.id();
        if let Ok(m) = signed.verify(&key) {
            for c in m.chunk_refs() {
                if !self.roots.contains(&c.root) {
                    self.roots.push(c.root);
                }
            }
        }
        let now = self.now();
        let mut drive = Drive::new(MeshConfig::default(), key, crypto_bytes()?);
        drive
            .add_manifest(&signed, now)
            .map_err(|e| JsValue::from_str(&format!("manifest: {e}")))?;
        if let Some(h) = hold {
            drive
                .mesh
                .insert_chunk(h, now)
                .map_err(|e| JsValue::from_str(&format!("hold: {e}")))?;
        }
        self.drive = Some(drive);
        Ok(())
    }

    fn connect_ws(&mut self) -> Result<(), JsValue> {
        let url = to_ws(&self.cfg.server)?;
        let ws = WebSocket::new(&url)?;
        ws.set_binary_type(BinaryType::Arraybuffer);
        let inbox = Rc::clone(&self.inbox);
        let onmsg = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
            if let Some(t) = ev.data().as_string() {
                inbox.push(In::Ws(t));
            }
        });
        ws.set_onmessage(Some(onmsg.as_ref().unchecked_ref()));
        onmsg.forget();
        let inbox = Rc::clone(&self.inbox);
        let onclose = Closure::<dyn FnMut()>::new(move || inbox.push(In::WsGone));
        ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));
        onclose.forget();
        self.ws = Some(ws);
        Ok(())
    }

    fn tick(&mut self) {
        let evs = self.inbox.take();
        for ev in evs {
            self.on(ev);
        }
        self.apply_wants();
        self.apply_all();
        self.note_open_channels();
        let now = self.now();
        if let Some(drive) = self.drive.as_mut() {
            drive.tick(now);
        }
        self.pump();
        self.timeouts();
        self.rejoin();
        self.refresh();
        self.maybe_report();
    }

    fn on(&mut self, ev: In) {
        match ev {
            In::Ws(text) => self.on_signal(&text),
            In::WsGone => self.status = "closed".into(),
            In::LocalSdp { session, sdp } => self.on_local_sdp(session, sdp, true),
            In::AnswerSdp { session, sdp } => self.on_local_sdp(session, sdp, false),
            In::RemoteSet { session } => self.on_remote_set(session),
            In::Ice { session, cand } => self.on_local_ice(session, cand),
            In::Open { session } => {
                if let Some(l) = self.links.iter_mut().find(|l| l.session == session) {
                    l.open = true;
                }
                self.consider(session);
            }
            In::Data { session, bytes } => {
                let now = self.now();
                let sid = self
                    .links
                    .iter()
                    .find(|l| l.session == session)
                    .and_then(|l| l.mesh);
                if let (Some(sid), Some(drive)) = (sid, self.drive.as_mut()) {
                    drive.on_message(sid, &bytes, now);
                }
            }
            In::Closed { session } => {
                let found = self
                    .links
                    .iter()
                    .find(|l| l.session == session)
                    .map(|l| (l.remote, l.mesh));
                if let Some((remote, mesh)) = found {
                    self.fail(remote, session, mesh);
                }
            }
            In::Dc { session, dc } => {
                // Armed in `ondatachannel` before this tick. The offerer arms
                // at `createDataChannel` and never pushes `In::Dc`.
                if let Some(l) = self.links.iter_mut().find(|l| l.session == session) {
                    l.dc = Some(dc);
                }
            }
            In::Fetch { root, body } => {
                let now = self.now();
                self.fetches.remove(&root);
                if let Some(drive) = self.drive.as_mut() {
                    drive.fetch_done(root, None, body, now);
                }
            }
            In::SdpFail { session } => {
                let remote = self
                    .links
                    .iter()
                    .find(|l| l.session == session)
                    .map(|l| l.remote);
                if let Some(remote) = remote {
                    self.fail(remote, session, None);
                }
            }
        }
    }

    fn on_signal(&mut self, text: &str) {
        let v: serde_json::Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => return,
        };
        let kind = v.get("t").and_then(|t| t.as_str()).unwrap_or("");
        if !kind.is_empty() {
            self.last = kind.to_string();
        }
        if let Some(id) = self.local {
            web_sys::console::debug_1(&JsValue::from_str(&format!("mesh {id} {kind}")));
        }
        match kind {
            "welcome" => {
                let Some(id) = v.get("id").and_then(|s| s.as_str()).and_then(ConnId::parse) else {
                    return;
                };
                self.stun = v
                    .get("stun")
                    .and_then(|s| s.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let offer = self.cfg.dial != "answer";
                self.local = Some(id);
                self.dialer = Some(Dialer::new(id, PeerKind::Browser, offer));
                self.send_join();
                self.joined = true;
                self.last_join = now_ms();
                self.status = "connected".into();
            }
            "swarm" => {
                let Some(dialer) = self.dialer.as_mut() else {
                    return;
                };
                let peers = parse_peers(&v);
                let actions = dialer.on_swarm(&peers);
                self.apply(actions);
            }
            "offer" => self.on_offer(&v),
            "answer" => self.on_answer(&v),
            "ice" => self.on_remote_ice(&v),
            "bye" => self.on_bye(&v),
            "error" => {
                let code = v.get("code").and_then(|c| c.as_str()).unwrap_or("");
                self.last = format!("error:{code}");
                web_sys::console::debug_1(&JsValue::from_str(&format!("mesh error {code}")));
            }
            _ => {}
        }
    }

    fn apply(&mut self, actions: Vec<DialAction>) {
        for a in actions {
            match a {
                DialAction::Offer {
                    to,
                    session,
                    transport,
                } => {
                    if transport == Transport::Webrtc {
                        let _ = self.start_offer(to, session);
                    }
                }
                DialAction::Answer { .. } => {}
                DialAction::Bye { session } => {
                    self.send_bye(session);
                    self.drop_unopened(session);
                }
            }
        }
    }

    fn start_offer(&mut self, to: ConnId, session: [u8; 16]) -> Result<(), JsValue> {
        let pc = self.make_pc()?;
        self.hook_ice(&pc, session);
        let init = RtcDataChannelInit::new();
        init.set_ordered(true);
        let dc = pc.create_data_channel_with_data_channel_dict("mesh", &init);
        self.hook_dc(&dc, session);
        self.links.push(Link {
            remote: to,
            session,
            pc: pc.clone(),
            dc: Some(dc),
            local_sdp: String::new(),
            remote_sdp: String::new(),
            mesh: None,
            born: now_ms(),
            sdp_sent: false,
            open: false,
            remote_ice: Vec::new(),
            local_ice: Vec::new(),
        });
        let inbox = Rc::clone(&self.inbox);
        spawn_local(async move {
            match local_offer(pc).await {
                Ok(sdp) => inbox.push(In::LocalSdp { session, sdp }),
                Err(_) => inbox.push(In::SdpFail { session }),
            }
        });
        Ok(())
    }

    fn on_offer(&mut self, v: &serde_json::Value) {
        let Some(dialer) = self.dialer.as_mut() else {
            return;
        };
        let Some(from) = v
            .get("from")
            .and_then(|s| s.as_str())
            .and_then(ConnId::parse)
        else {
            return;
        };
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return;
        };
        let Some(transport) = v
            .get("transport")
            .and_then(|s| s.as_str())
            .and_then(Transport::parse)
        else {
            return;
        };
        let Some(sdp) = v.get("sdp").and_then(|s| s.as_str()).map(str::to_string) else {
            return;
        };
        let actions = dialer.on_offer(from, session, transport);
        let mut answer = false;
        for a in actions {
            match a {
                DialAction::Bye { session } => {
                    self.send_bye(session);
                    self.drop_unopened(session);
                }
                DialAction::Answer { .. } => answer = true,
                DialAction::Offer { .. } => {}
            }
        }
        if answer && transport == Transport::Webrtc {
            let _ = self.start_answer(from, session, sdp);
        }
    }

    fn start_answer(
        &mut self,
        from: ConnId,
        session: [u8; 16],
        offer: String,
    ) -> Result<(), JsValue> {
        let pc = self.make_pc()?;
        self.hook_ice(&pc, session);
        self.hook_data_channel(&pc, session);
        self.links.push(Link {
            remote: from,
            session,
            pc: pc.clone(),
            dc: None,
            local_sdp: String::new(),
            remote_sdp: offer.clone(),
            mesh: None,
            born: now_ms(),
            sdp_sent: false,
            open: false,
            remote_ice: Vec::new(),
            local_ice: Vec::new(),
        });
        let inbox = Rc::clone(&self.inbox);
        spawn_local(async move {
            match local_answer(pc, offer).await {
                Ok(sdp) => inbox.push(In::AnswerSdp { session, sdp }),
                Err(_) => inbox.push(In::SdpFail { session }),
            }
        });
        Ok(())
    }

    fn on_answer(&mut self, v: &serde_json::Value) {
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return;
        };
        let Some(sdp) = v.get("sdp").and_then(|s| s.as_str()).map(str::to_string) else {
            return;
        };
        let Some(pc) = self
            .links
            .iter_mut()
            .find(|l| l.session == session)
            .map(|l| {
                l.remote_sdp = sdp.clone();
                l.pc.clone()
            })
        else {
            return;
        };
        let inbox = Rc::clone(&self.inbox);
        spawn_local(async move {
            let init = RtcSessionDescriptionInit::new(RtcSdpType::Answer);
            init.set_sdp(&sdp);
            if JsFuture::from(pc.set_remote_description(&init))
                .await
                .is_err()
            {
                inbox.push(In::SdpFail { session });
            } else {
                inbox.push(In::RemoteSet { session });
            }
        });
    }

    fn on_local_sdp(&mut self, session: [u8; 16], sdp: String, offer: bool) {
        let prepared = {
            let Some(link) = self.links.iter_mut().find(|l| l.session == session) else {
                return;
            };
            let to = link.remote;
            link.local_sdp = sdp.clone();
            link.sdp_sent = true;
            // Gathering finished before the SDP was sent. The trickle form of
            // those lines carries extra tokens, so it is not a substring.
            // Sending them again makes str0m drop the channel.
            let ice: Vec<String> = std::mem::take(&mut link.local_ice)
                .into_iter()
                .filter(|c| !crate::candidate::candidate_in_sdp(&sdp, c))
                .collect();
            let msg = if offer {
                serde_json::json!({
                    "t": "offer",
                    "to": to.hex(),
                    "session": ids::encode(&session),
                    "transport": "webrtc",
                    "sdp": sdp,
                })
            } else {
                serde_json::json!({
                    "t": "answer",
                    "session": ids::encode(&session),
                    "transport": "webrtc",
                    "sdp": sdp,
                })
            };
            (msg.to_string(), ice)
        };
        let (msg, ice) = prepared;
        self.send(msg);
        for cand in ice {
            self.send_ice(session, &cand);
        }
        self.consider(session);
    }

    fn on_remote_set(&mut self, session: [u8; 16]) {
        let queued = self
            .links
            .iter_mut()
            .find(|l| l.session == session)
            .map(|l| std::mem::take(&mut l.remote_ice))
            .unwrap_or_default();
        if let Some(pc) = self
            .links
            .iter()
            .find(|l| l.session == session)
            .map(|l| l.pc.clone())
        {
            for cand in queued {
                add_ice(&pc, &cand);
            }
        }
        self.consider(session);
    }

    fn on_local_ice(&mut self, session: [u8; 16], cand: String) {
        let send = {
            let Some(link) = self.links.iter_mut().find(|l| l.session == session) else {
                return;
            };
            if !link.sdp_sent {
                link.local_ice.push(cand);
                return;
            }
            // Same address as a line already in the SDP, or the channel is
            // already up: trickling it resets the native association.
            !(link.open || crate::candidate::candidate_in_sdp(&link.local_sdp, &cand))
        };
        if send {
            self.send_ice(session, &cand);
        }
    }

    fn on_remote_ice(&mut self, v: &serde_json::Value) {
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return;
        };
        let Some(cand) = v
            .get("candidate")
            .and_then(|s| s.as_str())
            .map(str::to_string)
        else {
            return;
        };
        let ready = {
            let Some(link) = self.links.iter_mut().find(|l| l.session == session) else {
                return;
            };
            if link.remote_sdp.is_empty() {
                link.remote_ice.push(cand);
                return;
            }
            link.pc.clone()
        };
        add_ice(&ready, &cand);
    }

    fn on_bye(&mut self, v: &serde_json::Value) {
        let Some(session) = v
            .get("session")
            .and_then(|s| s.as_str())
            .and_then(ids::decode::<16>)
        else {
            return;
        };
        if self.links.iter().any(|l| l.session == session) {
            return;
        }
        if let Some(d) = self.dialer.as_mut() {
            d.on_bye(session);
        }
    }

    fn consider(&mut self, session: [u8; 16]) {
        let Some(link) = self.links.iter().find(|l| l.session == session) else {
            return;
        };
        if link.mesh.is_some() || !link.open {
            return;
        }
        if link.local_sdp.is_empty() || link.remote_sdp.is_empty() {
            return;
        }
        let cap = transport_capacity(&link.local_sdp, &link.remote_sdp);
        let remote = link.remote;
        if !capacity_admitted(cap) {
            self.fail(remote, session, None);
            return;
        }
        let now = self.now();
        let sid = match self.drive.as_mut() {
            Some(drive) => drive.open_session(now, cap),
            None => return,
        };
        match sid {
            Ok(sid) => {
                if let Some(l) = self.links.iter_mut().find(|l| l.session == session) {
                    l.mesh = Some(sid);
                }
                if let Some(d) = self.dialer.as_mut() {
                    d.commit(remote);
                }
                self.send_bye(session);
            }
            Err(_) => self.fail(remote, session, None),
        }
    }

    fn pump(&mut self) {
        let now = self.now();
        let gone = {
            let Inner { drive, links, .. } = self;
            let Some(drive) = drive.as_mut() else {
                return;
            };
            let mut limits = BTreeSet::new();
            for sid in drive.mesh.sessions_with_output() {
                if let Some(limit) = drive.mesh.send_limit(sid) {
                    if links
                        .iter()
                        .find(|l| l.mesh == Some(sid))
                        .is_some_and(|l| l.can_send(limit))
                    {
                        limits.insert(sid);
                    }
                }
            }
            drive.pump(
                now,
                |sid, _limit| limits.contains(&sid),
                |sid, bytes| {
                    let Some(l) = links.iter().find(|l| l.mesh == Some(sid)) else {
                        return Err(());
                    };
                    l.write(bytes)
                },
            );
            links
                .iter()
                .filter_map(|l| match l.mesh {
                    Some(sid) if drive.mesh.session_stats(sid).is_none() => Some(l.session),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for session in gone {
            self.drop_link(session);
        }
    }

    fn timeouts(&mut self) {
        let now = now_ms();
        let stale: Vec<(ConnId, [u8; 16])> = self
            .links
            .iter()
            .filter(|l| l.mesh.is_none() && now - l.born > 10_000.0)
            .map(|l| (l.remote, l.session))
            .collect();
        for (remote, session) in stale {
            self.fail(remote, session, None);
        }
    }

    /// `ondatachannel` can deliver a channel that is already open. The open
    /// event does not fire again if the handler is attached late.
    fn note_open_channels(&mut self) {
        let sessions: Vec<[u8; 16]> = self
            .links
            .iter()
            .filter(|l| !l.open)
            .filter(|l| {
                l.dc.as_ref()
                    .is_some_and(|dc| dc.ready_state() == RtcDataChannelState::Open)
            })
            .map(|l| l.session)
            .collect();
        for session in sessions {
            if let Some(l) = self.links.iter_mut().find(|l| l.session == session) {
                l.open = true;
            }
            self.consider(session);
        }
    }

    fn apply_wants(&mut self) {
        if self.wants_done || !self.cfg.auto {
            return;
        }
        let now = self.now();
        let Some(drive) = self.drive.as_mut() else {
            return;
        };
        for h in &self.cfg.want_bg {
            if let Some(id) = ChunkId::from_hex(h) {
                let _ = drive.mesh.want(id, Priority::Background, now);
            }
        }
        for h in &self.cfg.want_urgent {
            if let Some(id) = ChunkId::from_hex(h) {
                let _ = drive.mesh.want(id, Priority::Urgent, now);
            }
        }
        self.wants_done = true;
    }

    fn apply_all(&mut self) {
        if !self.want_all {
            return;
        }
        let roots = self.roots.clone();
        let now = self.now();
        let Some(drive) = self.drive.as_mut() else {
            return;
        };
        for r in roots {
            let _ = drive.mesh.want(r, Priority::Urgent, now);
        }
        self.want_all = false;
    }

    fn start_fetches(&mut self) {
        let Some(drive) = self.drive.as_mut() else {
            return;
        };
        let roots = drive.take_fetches();
        let cap = drive.chunk_size().max(1) as usize;
        let server = self.cfg.server.clone();
        for root in roots {
            if !self.fetches.insert(root) {
                continue;
            }
            let url = format!("{}/chunks/{}", server.trim_end_matches('/'), root.to_hex());
            let inbox = Rc::clone(&self.inbox);
            spawn_local(async move {
                let body = match get_bytes(&url, cap.saturating_add(1)).await {
                    Ok(b) if b.len() <= cap => Ok(b),
                    _ => Err(()),
                };
                inbox.push(In::Fetch { root, body });
            });
        }
    }

    fn rejoin(&mut self) {
        if self.joined && now_ms() - self.last_join >= 25_000.0 {
            self.send_join();
            self.last_join = now_ms();
        }
    }

    fn refresh(&mut self) {
        self.start_fetches();
        let Some(drive) = self.drive.as_ref() else {
            return;
        };
        let t = drive.mesh.totals();
        self.up = t.chunks_up;
        self.down = t.chunks_down;
        self.peers = self.links.iter().filter(|l| l.mesh.is_some()).count();
        self.held = self
            .roots
            .iter()
            .copied()
            .filter(|r| drive.mesh.holds(r))
            .collect();
    }

    fn maybe_report(&mut self) {
        if self.cfg.report.is_empty() {
            return;
        }
        let now = now_ms();
        if now - self.last_report < 1000.0 {
            return;
        }
        self.last_report = now;
        let url = self.cfg.report.clone();
        let body = self.stats_body();
        spawn_local(async move {
            let _ = post_text(&url, &body).await;
        });
    }

    fn stats_body(&self) -> String {
        serde_json::json!({
            "status": self.status,
            "chunks_up": self.up,
            "chunks_down": self.down,
            "peers": self.peers,
            "last": self.last,
            "held": self.held.iter().map(|c| c.to_hex()).collect::<Vec<_>>(),
        })
        .to_string()
    }

    fn fail(&mut self, remote: ConnId, session: [u8; 16], mesh: Option<SessionId>) {
        if let Some(sid) = mesh {
            let now = self.now();
            if let Some(drive) = self.drive.as_mut() {
                drive.close_transport(sid, now);
            }
        }
        if let Some(d) = self.dialer.as_mut() {
            d.forget(remote);
        }
        self.send_bye(session);
        self.drop_link(session);
    }

    fn drop_unopened(&mut self, session: [u8; 16]) {
        if self
            .links
            .iter()
            .any(|l| l.session == session && l.mesh.is_none())
        {
            self.drop_link(session);
        }
    }

    fn drop_link(&mut self, session: [u8; 16]) {
        if let Some(i) = self.links.iter().position(|l| l.session == session) {
            let link = self.links.remove(i);
            if let Some(dc) = &link.dc {
                dc.close();
            }
            link.pc.close();
            if let Some(d) = self.dialer.as_mut() {
                if link.mesh.is_some() {
                    d.forget(link.remote);
                }
            }
        }
    }

    fn send_join(&self) {
        let msg = serde_json::json!({
            "t": "join",
            "manifests": [ids::encode(&self.manifest)],
            "transports": ["webrtc"],
        });
        self.send(msg.to_string());
    }

    fn send_bye(&self, session: [u8; 16]) {
        let msg = serde_json::json!({
            "t": "bye",
            "session": ids::encode(&session),
        });
        self.send(msg.to_string());
    }

    fn send_ice(&self, session: [u8; 16], cand: &str) {
        let msg = serde_json::json!({
            "t": "ice",
            "session": ids::encode(&session),
            "candidate": cand,
        });
        self.send(msg.to_string());
    }

    fn send(&self, text: String) {
        if let Some(ws) = &self.ws {
            let _ = ws.send_with_str(&text);
        }
    }

    fn make_pc(&self) -> Result<RtcPeerConnection, JsValue> {
        let cfg = RtcConfiguration::new();
        let servers = js_sys::Array::new();
        for s in &self.stun {
            let ice = RtcIceServer::new();
            let urls = js_sys::Array::of1(&JsValue::from_str(s));
            ice.set_urls(&urls);
            servers.push(&ice);
        }
        cfg.set_ice_servers(&servers);
        RtcPeerConnection::new_with_configuration(&cfg)
    }

    fn hook_ice(&self, pc: &RtcPeerConnection, session: [u8; 16]) {
        let inbox = Rc::clone(&self.inbox);
        let cb = Closure::<dyn FnMut(RtcPeerConnectionIceEvent)>::new(
            move |ev: RtcPeerConnectionIceEvent| {
                if let Some(c) = ev.candidate() {
                    let line = c.candidate();
                    if !line.is_empty() {
                        inbox.push(In::Ice {
                            session,
                            cand: line,
                        });
                    }
                }
            },
        );
        pc.set_onicecandidate(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }

    fn hook_dc(&self, dc: &RtcDataChannel, session: [u8; 16]) {
        arm_dc(dc, session, &self.inbox);
    }

    fn hook_data_channel(&self, pc: &RtcPeerConnection, session: [u8; 16]) {
        let inbox = Rc::clone(&self.inbox);
        let cb = Closure::<dyn FnMut(RtcDataChannelEvent)>::new(move |ev: RtcDataChannelEvent| {
            let dc = ev.channel();
            // Chromium can deliver bytes before the next tick. Arm here, in
            // the callback, so binaryType is arraybuffer before that happens.
            arm_dc(&dc, session, &inbox);
            inbox.push(In::Dc { session, dc });
        });
        pc.set_ondatachannel(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }

    fn now(&self) -> u64 {
        now_ms() as u64
    }
}

impl Link {
    fn can_send(&self, limit: usize) -> bool {
        let Some(dc) = &self.dc else {
            return false;
        };
        if dc.ready_state() != RtcDataChannelState::Open {
            return false;
        }
        f64::from(dc.buffered_amount()) + limit as f64 <= BUFFER_LIMIT
    }

    fn write(&self, bytes: &[u8]) -> Result<(), ()> {
        let dc = self.dc.as_ref().ok_or(())?;
        dc.send_with_u8_array(bytes).map_err(|_| ())
    }
}

fn arm_dc(dc: &RtcDataChannel, session: [u8; 16], inbox: &Rc<Inbox>) {
    // The default binary type is Blob. Mesh messages are raw bytes.
    dc.set_binary_type(RtcDataChannelType::Arraybuffer);
    let inbox_open = Rc::clone(inbox);
    let open = Closure::<dyn FnMut()>::new(move || inbox_open.push(In::Open { session }));
    dc.set_onopen(Some(open.as_ref().unchecked_ref()));
    open.forget();
    if dc.ready_state() == RtcDataChannelState::Open {
        inbox.push(In::Open { session });
    }
    let inbox_msg = Rc::clone(inbox);
    let msg = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        let data = ev.data();
        let Some(buf) = data.dyn_ref::<js_sys::ArrayBuffer>() else {
            return;
        };
        inbox_msg.push(In::Data {
            session,
            bytes: js_sys::Uint8Array::new(buf).to_vec(),
        });
    });
    dc.set_onmessage(Some(msg.as_ref().unchecked_ref()));
    msg.forget();
    let inbox_closed = Rc::clone(inbox);
    let closed = Closure::<dyn FnMut()>::new(move || inbox_closed.push(In::Closed { session }));
    dc.set_onclose(Some(closed.as_ref().unchecked_ref()));
    closed.forget();
}

fn add_ice(pc: &RtcPeerConnection, cand: &str) {
    let init = RtcIceCandidateInit::new(cand);
    let _ = pc.add_ice_candidate_with_opt_rtc_ice_candidate_init(Some(&init));
}

async fn local_offer(pc: RtcPeerConnection) -> Result<String, JsValue> {
    let offer = JsFuture::from(pc.create_offer()).await?;
    let sdp = js_sys::Reflect::get(&offer, &JsValue::from_str("sdp"))?
        .as_string()
        .unwrap_or_default();
    let munged = munge_max_message_size(&sdp);
    let init = RtcSessionDescriptionInit::new(RtcSdpType::Offer);
    init.set_sdp(&munged);
    JsFuture::from(pc.set_local_description(&init)).await?;
    wait_gather(&pc).await;
    Ok(gathered_sdp(&pc, munged))
}

async fn local_answer(pc: RtcPeerConnection, offer: String) -> Result<String, JsValue> {
    let remote = RtcSessionDescriptionInit::new(RtcSdpType::Offer);
    remote.set_sdp(&offer);
    JsFuture::from(pc.set_remote_description(&remote)).await?;
    let answer = JsFuture::from(pc.create_answer()).await?;
    let sdp = js_sys::Reflect::get(&answer, &JsValue::from_str("sdp"))?
        .as_string()
        .unwrap_or_default();
    let munged = munge_max_message_size(&sdp);
    let local = RtcSessionDescriptionInit::new(RtcSdpType::Answer);
    local.set_sdp(&munged);
    JsFuture::from(pc.set_local_description(&local)).await?;
    wait_gather(&pc).await;
    Ok(gathered_sdp(&pc, munged))
}

/// SDP after gathering, so host candidates are in the offer or answer.
fn gathered_sdp(pc: &RtcPeerConnection, fallback: String) -> String {
    pc.local_description()
        .map(|d| d.sdp())
        .filter(|s| s.contains("a=max-message-size:"))
        .unwrap_or(fallback)
}

async fn wait_gather(pc: &RtcPeerConnection) {
    let start = now_ms();
    while pc.ice_gathering_state() != RtcIceGatheringState::Complete && now_ms() - start < 2000.0 {
        delay(50).await;
    }
}

async fn delay(ms: i32) {
    let p = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window()
            .and_then(|w| w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms));
    });
    let _ = JsFuture::from(p).await;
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

fn to_ws(server: &str) -> Result<String, JsValue> {
    let base = server.trim().trim_end_matches('/');
    if let Some(rest) = base.strip_prefix("http://") {
        return Ok(format!("ws://{rest}/mesh/v1"));
    }
    if let Some(rest) = base.strip_prefix("https://") {
        return Ok(format!("wss://{rest}/mesh/v1"));
    }
    Err(JsValue::from_str("server url"))
}

fn parse_key(hex: &str) -> Result<VerifyingKey, JsValue> {
    let bytes = ids::decode::<32>(hex.trim()).ok_or_else(|| JsValue::from_str("publisher key"))?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| JsValue::from_str("publisher key"))
}

fn crypto_bytes() -> Result<[u8; 32], JsValue> {
    let mut b = [0u8; 32];
    window()?
        .crypto()?
        .get_random_values_with_u8_array(&mut b)?;
    Ok(b)
}

fn window() -> Result<Window, JsValue> {
    web_sys::window().ok_or_else(|| JsValue::from_str("no window"))
}

fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map(|p| p.now())
        .unwrap_or(0.0)
}

async fn get_bytes(url: &str, max: usize) -> Result<Vec<u8>, JsValue> {
    let resp_val = JsFuture::from(window()?.fetch_with_str(url)).await?;
    let resp: Response = resp_val.dyn_into()?;
    if !resp.ok() {
        return Err(JsValue::from_str("http"));
    }
    if let Ok(Some(len)) = resp.headers().get("content-length") {
        if len.parse::<usize>().unwrap_or(0) > max {
            return Err(JsValue::from_str("too long"));
        }
    }
    let buf = JsFuture::from(resp.array_buffer()?).await?;
    let arr = js_sys::Uint8Array::new(&buf);
    if arr.length() as usize > max {
        return Err(JsValue::from_str("too long"));
    }
    Ok(arr.to_vec())
}

async fn http_text(url: &str) -> Result<String, JsValue> {
    let resp_val = JsFuture::from(window()?.fetch_with_str(url)).await?;
    let resp: Response = resp_val.dyn_into()?;
    if !resp.ok() {
        return Err(JsValue::from_str("http"));
    }
    let text = JsFuture::from(resp.text()?).await?;
    text.as_string().ok_or_else(|| JsValue::from_str("body"))
}

async fn post_text(url: &str, body: &str) -> Result<(), JsValue> {
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_body(&JsValue::from_str(body));
    let req = Request::new_with_str_and_init(url, &init)?;
    let _ = JsFuture::from(window()?.fetch_with_request(&req)).await?;
    Ok(())
}
