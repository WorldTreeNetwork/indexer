//! Sans-IO signalling hub.
//!
//! The embedder supplies time, the connection id, and the observed source IP.
//! One input produces a bounded batch of outputs. The source IP is kept only
//! for the QUIC address rewrite and the per-address cap. It is never an
//! output and never logged.
//!
//! Maps are ordered, so a scripted trace is deterministic.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr};

use serde_json::{json, Map, Value};

use crate::ids::{self, rewrite_quic_addr, ConnId};

/// `connect` refused. The embedder accepts the WebSocket and closes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    Send { conn: ConnId, text: String },
    Close { conn: ConnId },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubStats {
    pub connections: usize,
    pub swarms: usize,
    pub sessions: usize,
}

/// Caps from the spec. Tests shrink them; production uses [`HubConfig::production`].
#[derive(Clone, Debug)]
pub struct HubConfig {
    pub max_connections: usize,
    pub max_swarms: usize,
    pub swarm_window: usize,
    pub per_ip: usize,
    pub max_manifests: usize,
    pub max_sessions_per_conn: usize,
    pub max_ice: u32,
    pub rate_per_sec: u32,
    pub rate_burst: u32,
    pub idle_ms: u64,
    pub session_ttl_ms: u64,
    pub outbound_bytes: usize,
    pub max_ice_candidate: usize,
    pub stun: Vec<String>,
}

impl HubConfig {
    pub fn production(stun: Vec<String>, per_ip: usize) -> Self {
        HubConfig {
            max_connections: 4096,
            max_swarms: 1024,
            swarm_window: 64,
            per_ip,
            max_manifests: 8,
            max_sessions_per_conn: 8,
            max_ice: 32,
            rate_per_sec: 32,
            rate_burst: 32,
            idle_ms: 60_000,
            session_ttl_ms: 30_000,
            outbound_bytes: 128 * 1024,
            max_ice_candidate: 1024,
            stun,
        }
    }
}

impl Default for HubConfig {
    fn default() -> Self {
        Self::production(Vec::new(), 32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Webrtc,
    Quic,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Webrtc => "webrtc",
            Kind::Quic => "quic",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "webrtc" => Some(Kind::Webrtc),
            "quic" => Some(Kind::Quic),
            _ => None,
        }
    }
}

struct Bucket {
    tokens: u32,
    last_ms: u64,
    acc_ms: u64,
}

impl Bucket {
    fn full(now: u64, burst: u32) -> Self {
        Bucket {
            tokens: burst,
            last_ms: now,
            acc_ms: 0,
        }
    }

    fn take(&mut self, now: u64, rate: u32, burst: u32) -> bool {
        if now > self.last_ms {
            self.acc_ms = self.acc_ms.saturating_add(now - self.last_ms);
            self.last_ms = now;
            if rate > 0 {
                let add = ((self.acc_ms as u128) * u128::from(rate) / 1000) as u32;
                if add > 0 {
                    let used = (u128::from(add) * 1000 / u128::from(rate)) as u64;
                    self.acc_ms = self.acc_ms.saturating_sub(used);
                    self.tokens = self.tokens.saturating_add(add).min(burst);
                }
            }
        }
        if self.tokens == 0 {
            false
        } else {
            self.tokens -= 1;
            true
        }
    }
}

struct Conn {
    source: IpAddr,
    transports: BTreeSet<String>,
    manifests: BTreeSet<[u8; 32]>,
    last_ms: u64,
    bucket: Bucket,
    queued: usize,
    sessions: usize,
}

struct Session {
    a: ConnId,
    b: ConnId,
    kind: Kind,
    created: u64,
    ice: u32,
    answered: bool,
}

/// In-memory signalling state for one process.
pub struct Hub {
    cfg: HubConfig,
    allowed: BTreeSet<[u8; 32]>,
    conns: BTreeMap<ConnId, Conn>,
    /// Manifest → member connection ids. Empty swarms are deleted.
    swarms: BTreeMap<[u8; 32], BTreeSet<ConnId>>,
    sessions: BTreeMap<[u8; 16], Session>,
    out: VecDeque<Output>,
}

impl Hub {
    pub fn new(cfg: HubConfig) -> Self {
        Hub {
            cfg,
            allowed: BTreeSet::new(),
            conns: BTreeMap::new(),
            swarms: BTreeMap::new(),
            sessions: BTreeMap::new(),
            out: VecDeque::new(),
        }
    }

    /// Replace the manifests a `join` may name. Existing members stay.
    pub fn set_manifests(&mut self, ids: impl IntoIterator<Item = [u8; 32]>) {
        self.allowed = ids.into_iter().collect();
    }

    pub fn connect(&mut self, id: ConnId, source: IpAddr, now: u64) -> Result<(), Full> {
        if self.conns.len() >= self.cfg.max_connections || self.conns.contains_key(&id) {
            return Err(Full);
        }
        if self.ip_count(source) >= self.cfg.per_ip {
            return Err(Full);
        }
        self.conns.insert(
            id,
            Conn {
                source,
                transports: BTreeSet::new(),
                manifests: BTreeSet::new(),
                last_ms: now,
                bucket: Bucket::full(now, self.cfg.rate_burst),
                queued: 0,
                sessions: 0,
            },
        );
        let welcome = json!({
            "t": "welcome",
            "id": id.hex(),
            "stun": self.cfg.stun,
        })
        .to_string();
        if !self.enqueue(id, welcome) {
            self.drop_conn(id, true);
            return Err(Full);
        }
        Ok(())
    }

    pub fn handle_text(&mut self, conn: ConnId, text: &str, now: u64) {
        if !self.conns.contains_key(&conn) {
            return;
        }
        if !self.allow(conn, now) {
            self.drop_conn(conn, true);
            return;
        }
        let value: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => {
                self.fail(conn, "bad-message", None, None);
                return;
            }
        };
        let Some(obj) = value.as_object() else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        let Some(t) = obj.get("t").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        match t {
            "join" => self.on_join(conn, obj),
            "offer" => self.on_offer(conn, obj, now),
            "answer" => self.on_answer(conn, obj),
            "ice" => self.on_ice(conn, obj),
            "bye" => self.on_bye(conn, obj),
            _ => self.fail(conn, "bad-message", None, None),
        }
    }

    pub fn handle_invalid(&mut self, conn: ConnId, _now: u64) {
        self.drop_conn(conn, true);
    }

    pub fn disconnect(&mut self, conn: ConnId, _now: u64) {
        self.drop_conn(conn, false);
    }

    pub fn handle_timeout(&mut self, now: u64) {
        let expired: Vec<[u8; 16]> = self
            .sessions
            .iter()
            .filter(|(_, s)| now >= s.created.saturating_add(self.cfg.session_ttl_ms))
            .map(|(id, _)| *id)
            .collect();
        for sid in expired {
            self.expire(sid);
        }
        let idle: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, c)| now >= c.last_ms.saturating_add(self.cfg.idle_ms))
            .map(|(id, _)| *id)
            .collect();
        for id in idle {
            self.drop_conn(id, true);
        }
    }

    /// Soonest absolute deadline, in the same clock as `now`.
    pub fn poll_timeout(&self) -> Option<u64> {
        let idle = self
            .conns
            .values()
            .map(|c| c.last_ms.saturating_add(self.cfg.idle_ms));
        let ttl = self
            .sessions
            .values()
            .map(|s| s.created.saturating_add(self.cfg.session_ttl_ms));
        idle.chain(ttl).min()
    }

    pub fn poll_output(&mut self) -> Option<Output> {
        self.out.pop_front()
    }

    /// The socket task wrote or dropped `n` bytes of this connection's queue.
    pub fn drained(&mut self, conn: ConnId, n: usize) {
        if let Some(c) = self.conns.get_mut(&conn) {
            c.queued = c.queued.saturating_sub(n);
        }
    }

    pub fn stats(&self) -> HubStats {
        HubStats {
            connections: self.conns.len(),
            swarms: self.swarms.len(),
            sessions: self.sessions.len(),
        }
    }

    fn ip_count(&self, ip: IpAddr) -> usize {
        self.conns.values().filter(|c| c.source == ip).count()
    }

    fn allow(&mut self, conn: ConnId, now: u64) -> bool {
        let rate = self.cfg.rate_per_sec;
        let burst = self.cfg.rate_burst;
        let Some(c) = self.conns.get_mut(&conn) else {
            return false;
        };
        if !c.bucket.take(now, rate, burst) {
            return false;
        }
        c.last_ms = now;
        true
    }

    fn fail(&mut self, conn: ConnId, code: &str, session: Option<&str>, manifest: Option<&str>) {
        let mut m = Map::new();
        m.insert("t".into(), json!("error"));
        m.insert("code".into(), json!(code));
        if let Some(s) = session {
            m.insert("session".into(), json!(s));
        }
        if let Some(id) = manifest {
            m.insert("manifest".into(), json!(id));
        }
        let _ = self.enqueue(conn, Value::Object(m).to_string());
    }

    fn enqueue(&mut self, conn: ConnId, text: String) -> bool {
        let n = text.len();
        let Some(c) = self.conns.get_mut(&conn) else {
            return false;
        };
        if c.queued.saturating_add(n) > self.cfg.outbound_bytes {
            return false;
        }
        c.queued += n;
        self.out.push_back(Output::Send { conn, text });
        true
    }

    fn on_join(&mut self, conn: ConnId, obj: &Map<String, Value>) {
        let Some(mans) = obj.get("manifests").and_then(|v| v.as_array()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        let Some(trans) = obj.get("transports").and_then(|v| v.as_array()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        if mans.is_empty() || mans.len() > 8 {
            self.fail(conn, "bad-message", None, None);
            return;
        }
        let mut ids: Vec<[u8; 32]> = Vec::new();
        for m in mans {
            let Some(s) = m.as_str() else {
                self.fail(conn, "bad-message", None, None);
                return;
            };
            let Some(id) = ids::decode::<32>(s) else {
                self.fail(conn, "bad-message", None, None);
                return;
            };
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let mut names: Vec<String> = Vec::new();
        for t in trans {
            let Some(s) = t.as_str() else {
                self.fail(conn, "bad-message", None, None);
                return;
            };
            names.push(s.to_string());
        }
        if let Some(c) = self.conns.get_mut(&conn) {
            for n in &names {
                if n == "webrtc" || n == "quic" {
                    c.transports.insert(n.clone());
                }
            }
        }

        let mut unknown: Vec<[u8; 32]> = Vec::new();
        let mut already: Vec<[u8; 32]> = Vec::new();
        let mut fresh: Vec<[u8; 32]> = Vec::new();
        for id in ids {
            if !self.allowed.contains(&id) {
                unknown.push(id);
            } else if self
                .conns
                .get(&conn)
                .is_some_and(|c| c.manifests.contains(&id))
            {
                already.push(id);
            } else {
                fresh.push(id);
            }
        }
        let have = self
            .conns
            .get(&conn)
            .map(|c| c.manifests.len())
            .unwrap_or(0);
        if have + fresh.len() > self.cfg.max_manifests {
            self.fail(conn, "too-many-manifests", None, None);
            fresh.clear();
        }
        for id in &unknown {
            self.fail(conn, "unknown-manifest", None, Some(&ids::encode(id)));
        }
        let mut reply = already;
        for id in fresh {
            if !self.swarms.contains_key(&id) && self.swarms.len() >= self.cfg.max_swarms {
                self.fail(conn, "too-many-swarms", None, Some(&ids::encode(&id)));
                continue;
            }
            self.swarms.entry(id).or_default().insert(conn);
            if let Some(c) = self.conns.get_mut(&conn) {
                c.manifests.insert(id);
            }
            reply.push(id);
        }
        for id in reply {
            let text = self.swarm_msg(conn, id);
            if !self.enqueue(conn, text) {
                self.drop_conn(conn, true);
                return;
            }
        }
    }

    fn swarm_msg(&self, viewer: ConnId, manifest: [u8; 32]) -> String {
        let members: Vec<ConnId> = self
            .swarms
            .get(&manifest)
            .map(|s| s.iter().copied().filter(|id| *id != viewer).collect())
            .unwrap_or_default();
        let peers: Vec<Value> = if members.is_empty() {
            Vec::new()
        } else {
            let n = members.len();
            let start = (viewer.as_u128() % n as u128) as usize;
            let take = n.min(self.cfg.swarm_window);
            (0..take)
                .map(|i| {
                    let id = members[(start + i) % n];
                    let transports: Vec<&str> = self
                        .conns
                        .get(&id)
                        .map(|c| c.transports.iter().map(|s| s.as_str()).collect())
                        .unwrap_or_default();
                    json!({ "id": id.hex(), "transports": transports })
                })
                .collect()
        };
        json!({
            "t": "swarm",
            "manifest": ids::encode(&manifest),
            "peers": peers,
        })
        .to_string()
    }

    fn on_offer(&mut self, conn: ConnId, obj: &Map<String, Value>, now: u64) {
        let Some(transport) = obj.get("transport").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        // An unknown transport name is ignored: no error, no session.
        let Some(kind) = Kind::parse(transport) else {
            return;
        };
        let Some(raw_to) = obj.get("to").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        let Some(raw_session) = obj.get("session").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        let Some(sid) = ids::decode::<16>(raw_session) else {
            self.fail(conn, "bad-message", Some(raw_session), None);
            return;
        };
        let Some(to) = ConnId::parse(raw_to) else {
            self.fail(conn, "bad-message", Some(raw_session), None);
            return;
        };
        let body = match kind {
            Kind::Webrtc => {
                if obj.get("addr").is_some() {
                    self.fail(conn, "bad-message", Some(raw_session), None);
                    return;
                }
                let Some(sdp) = obj.get("sdp") else {
                    self.fail(conn, "bad-message", Some(raw_session), None);
                    return;
                };
                if sdp.as_str().is_some_and(|s| s.is_empty()) || sdp.is_null() {
                    self.fail(conn, "bad-message", Some(raw_session), None);
                    return;
                }
                json!({ "sdp": sdp })
            }
            Kind::Quic => {
                let Some(fp) = obj.get("fingerprint").and_then(|v| v.as_str()) else {
                    self.fail(conn, "bad-message", Some(raw_session), None);
                    return;
                };
                if ids::decode::<32>(fp).is_none() {
                    self.fail(conn, "bad-message", Some(raw_session), None);
                    return;
                }
                let Some(addr_s) = obj.get("addr").and_then(|v| v.as_str()) else {
                    self.fail(conn, "bad-message", Some(raw_session), None);
                    return;
                };
                let Ok(addr) = addr_s.parse::<SocketAddr>() else {
                    self.fail(conn, "bad-message", Some(raw_session), None);
                    return;
                };
                let source = self.conns.get(&conn).map(|c| c.source);
                let Some(source) = source else {
                    return;
                };
                let addr = rewrite_quic_addr(addr, source);
                json!({ "fingerprint": fp, "addr": addr.to_string() })
            }
        };
        if self.sessions.contains_key(&sid) {
            self.fail(conn, "bad-message", Some(raw_session), None);
            return;
        }
        if to == conn {
            return;
        }
        if !self.shares(conn, to) {
            self.fail(conn, "no-such-peer", Some(raw_session), None);
            return;
        }
        if !self.room(conn) || !self.room(to) {
            self.fail(conn, "too-many-sessions", Some(raw_session), None);
            return;
        }
        let mut msg = Map::new();
        msg.insert("t".into(), json!("offer"));
        msg.insert("from".into(), json!(conn.hex()));
        msg.insert("session".into(), json!(raw_session));
        msg.insert("transport".into(), json!(kind.as_str()));
        if let Some(extra) = body.as_object() {
            for (k, v) in extra {
                msg.insert(k.clone(), v.clone());
            }
        }
        let text = Value::Object(msg).to_string();
        if !self.enqueue(to, text) {
            self.fail(conn, "peer-busy", Some(raw_session), None);
            return;
        }
        self.sessions.insert(
            sid,
            Session {
                a: conn,
                b: to,
                kind,
                created: now,
                ice: 0,
                answered: false,
            },
        );
        self.bump(conn, 1);
        self.bump(to, 1);
    }

    fn on_answer(&mut self, conn: ConnId, obj: &Map<String, Value>) {
        let Some(raw) = obj.get("session").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        let Some(sid) = ids::decode::<16>(raw) else {
            self.fail(conn, "bad-message", Some(raw), None);
            return;
        };
        let Some(session) = self.sessions.get(&sid) else {
            self.fail(conn, "no-such-session", Some(raw), None);
            return;
        };
        if session.b != conn {
            self.fail(conn, "no-such-session", Some(raw), None);
            return;
        }
        if session.answered {
            return;
        }
        let kind = session.kind;
        let to = session.a;
        let body = match kind {
            Kind::Webrtc => {
                let Some(sdp) = obj.get("sdp") else {
                    self.fail(conn, "bad-message", Some(raw), None);
                    return;
                };
                json!({ "sdp": sdp })
            }
            Kind::Quic => {
                let Some(fp) = obj.get("fingerprint").and_then(|v| v.as_str()) else {
                    self.fail(conn, "bad-message", Some(raw), None);
                    return;
                };
                if ids::decode::<32>(fp).is_none() {
                    self.fail(conn, "bad-message", Some(raw), None);
                    return;
                }
                json!({ "fingerprint": fp })
            }
        };
        let transport_ok = obj
            .get("transport")
            .and_then(|v| v.as_str())
            .and_then(Kind::parse)
            == Some(kind);
        if !transport_ok {
            self.fail(conn, "bad-message", Some(raw), None);
            return;
        }
        let mut msg = Map::new();
        msg.insert("t".into(), json!("answer"));
        msg.insert("from".into(), json!(conn.hex()));
        msg.insert("session".into(), json!(raw));
        msg.insert("transport".into(), json!(kind.as_str()));
        if let Some(extra) = body.as_object() {
            for (k, v) in extra {
                msg.insert(k.clone(), v.clone());
            }
        }
        if !self.enqueue(to, Value::Object(msg).to_string()) {
            self.remove_session(sid);
            self.fail(conn, "peer-busy", Some(raw), None);
            return;
        }
        if let Some(s) = self.sessions.get_mut(&sid) {
            s.answered = true;
        }
    }

    fn on_ice(&mut self, conn: ConnId, obj: &Map<String, Value>) {
        let Some(raw) = obj.get("session").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        let Some(sid) = ids::decode::<16>(raw) else {
            self.fail(conn, "bad-message", Some(raw), None);
            return;
        };
        let Some(candidate) = obj.get("candidate").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", Some(raw), None);
            return;
        };
        if candidate.len() > self.cfg.max_ice_candidate {
            self.fail(conn, "bad-message", Some(raw), None);
            return;
        }
        let Some(session) = self.sessions.get(&sid) else {
            self.fail(conn, "no-such-session", Some(raw), None);
            return;
        };
        if session.a != conn && session.b != conn {
            self.fail(conn, "no-such-session", Some(raw), None);
            return;
        }
        if session.ice >= self.cfg.max_ice {
            return;
        }
        let other = if session.a == conn {
            session.b
        } else {
            session.a
        };
        let text = json!({
            "t": "ice",
            "from": conn.hex(),
            "session": raw,
            "candidate": candidate,
        })
        .to_string();
        if !self.enqueue(other, text) {
            self.remove_session(sid);
            self.fail(conn, "peer-busy", Some(raw), None);
            return;
        }
        if let Some(s) = self.sessions.get_mut(&sid) {
            s.ice = s.ice.saturating_add(1);
        }
    }

    fn on_bye(&mut self, conn: ConnId, obj: &Map<String, Value>) {
        let Some(raw) = obj.get("session").and_then(|v| v.as_str()) else {
            self.fail(conn, "bad-message", None, None);
            return;
        };
        let Some(sid) = ids::decode::<16>(raw) else {
            self.fail(conn, "bad-message", Some(raw), None);
            return;
        };
        let Some(session) = self.sessions.get(&sid) else {
            self.fail(conn, "no-such-session", Some(raw), None);
            return;
        };
        if session.a != conn && session.b != conn {
            self.fail(conn, "no-such-session", Some(raw), None);
            return;
        }
        let other = if session.a == conn {
            session.b
        } else {
            session.a
        };
        let text = bye_from(conn, raw);
        self.remove_session(sid);
        if !self.enqueue(other, text) {
            self.fail(conn, "peer-busy", Some(raw), None);
        }
    }

    fn shares(&self, a: ConnId, b: ConnId) -> bool {
        let Some(ca) = self.conns.get(&a) else {
            return false;
        };
        let Some(cb) = self.conns.get(&b) else {
            return false;
        };
        ca.manifests.iter().any(|m| cb.manifests.contains(m))
    }

    fn room(&self, id: ConnId) -> bool {
        self.conns
            .get(&id)
            .is_some_and(|c| c.sessions < self.cfg.max_sessions_per_conn)
    }

    fn bump(&mut self, id: ConnId, delta: isize) {
        if let Some(c) = self.conns.get_mut(&id) {
            if delta >= 0 {
                c.sessions = c.sessions.saturating_add(delta as usize);
            } else {
                c.sessions = c.sessions.saturating_sub((-delta) as usize);
            }
        }
    }

    fn remove_session(&mut self, sid: [u8; 16]) {
        if let Some(s) = self.sessions.remove(&sid) {
            self.bump(s.a, -1);
            self.bump(s.b, -1);
        }
    }

    fn expire(&mut self, sid: [u8; 16]) {
        let Some(s) = self.sessions.remove(&sid) else {
            return;
        };
        self.bump(s.a, -1);
        self.bump(s.b, -1);
        let hex = ids::encode(&sid);
        let _ = self.enqueue(s.a, bye_from(s.b, &hex));
        let _ = self.enqueue(s.b, bye_from(s.a, &hex));
    }

    fn drop_conn(&mut self, id: ConnId, emit_close: bool) {
        let Some(conn) = self.conns.remove(&id) else {
            return;
        };
        let gone: Vec<[u8; 16]> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.a == id || s.b == id)
            .map(|(sid, _)| *sid)
            .collect();
        for sid in gone {
            if let Some(s) = self.sessions.remove(&sid) {
                let other = if s.a == id { s.b } else { s.a };
                self.bump(other, -1);
                let _ = self.enqueue(other, bye_from(id, &ids::encode(&sid)));
            }
        }
        for m in conn.manifests {
            if let Some(set) = self.swarms.get_mut(&m) {
                set.remove(&id);
                if set.is_empty() {
                    self.swarms.remove(&m);
                }
            }
        }
        self.out.retain(|o| match o {
            Output::Send { conn, .. } | Output::Close { conn } => *conn != id,
        });
        if emit_close {
            self.out.push_back(Output::Close { conn: id });
        }
    }
}

fn bye_from(from: ConnId, session: &str) -> String {
    json!({
        "t": "bye",
        "from": from.hex(),
        "session": session,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cid(n: u8) -> ConnId {
        let mut b = [0u8; 16];
        // A letter, so an uppercase copy of the hex is a different string.
        b[14] = 0x0a;
        b[15] = n;
        ConnId(b)
    }

    fn mid(n: u8) -> [u8; 32] {
        let mut b = [0u8; 32];
        b[31] = n;
        b
    }

    fn sid(n: u8) -> String {
        cid(n).hex()
    }

    fn ip() -> IpAddr {
        "203.0.113.5".parse().unwrap()
    }

    fn cfg() -> HubConfig {
        HubConfig {
            outbound_bytes: 64 * 1024,
            ..HubConfig::production(vec!["stun:example.invalid:3478".into()], 32)
        }
    }

    fn drain(h: &mut Hub) -> Vec<Output> {
        let mut v = Vec::new();
        while let Some(o) = h.poll_output() {
            v.push(o);
        }
        v
    }

    fn json_of(o: &Output) -> Value {
        match o {
            Output::Send { text, .. } => serde_json::from_str(text).unwrap(),
            Output::Close { .. } => json!({"t": "close"}),
        }
    }

    fn sends(outs: &[Output]) -> Vec<(ConnId, Value)> {
        outs.iter()
            .filter_map(|o| match o {
                Output::Send { conn, text } => Some((*conn, serde_json::from_str(text).unwrap())),
                Output::Close { .. } => None,
            })
            .collect()
    }

    fn ack(h: &mut Hub, outs: &[Output]) {
        for o in outs {
            if let Output::Send { conn, text } = o {
                h.drained(*conn, text.len());
            }
        }
    }

    fn settle(h: &mut Hub) {
        let outs = drain(h);
        ack(h, &outs);
    }

    fn join(h: &mut Hub, c: ConnId, manifest: [u8; 32], transports: &str) {
        let text = format!(
            r#"{{"t":"join","manifests":["{m}"],"transports":{transports}}}"#,
            m = ids::encode(&manifest),
        );
        h.handle_text(c, &text, 0);
    }

    fn pair(h: &mut Hub) -> (ConnId, ConnId) {
        let a = cid(1);
        let b = cid(2);
        h.set_manifests([mid(1)]);
        h.connect(a, ip(), 0).unwrap();
        h.connect(b, "203.0.113.6".parse().unwrap(), 0).unwrap();
        settle(h);
        join(h, a, mid(1), r#"["webrtc","quic"]"#);
        join(h, b, mid(1), r#"["webrtc"]"#);
        settle(h);
        (a, b)
    }

    #[test]
    fn production_caps_match_the_spec() {
        let c = HubConfig::default();
        assert_eq!(c.max_connections, 4096);
        assert_eq!(c.max_swarms, 1024);
        assert_eq!(c.swarm_window, 64);
        assert_eq!(c.per_ip, 32);
        assert_eq!(c.max_manifests, 8);
        assert_eq!(c.max_sessions_per_conn, 8);
        assert_eq!(c.max_ice, 32);
        assert_eq!(c.rate_burst, 32);
        assert_eq!(c.idle_ms, 60_000);
        assert_eq!(c.session_ttl_ms, 30_000);
        assert_eq!(c.outbound_bytes, 128 * 1024);
        assert!(c.stun.is_empty());
    }

    #[test]
    fn welcome_carries_the_id_and_stun_and_from_is_the_sender() {
        let mut h = Hub::new(cfg());
        let (a, b) = pair(&mut h);
        let offer = format!(
            r#"{{"t":"offer","to":"{b}","session":"{s}","transport":"webrtc","sdp":"v=0"}}"#,
            b = b.hex(),
            s = sid(9),
        );
        h.handle_text(a, &offer, 10);
        let outs = sends(&drain(&mut h));
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].0, b);
        assert_eq!(outs[0].1["from"], json!(a.hex()));
        assert!(outs[0].1.get("to").is_none());
        assert_eq!(outs[0].1["sdp"], json!("v=0"));
        assert_eq!(h.stats().sessions, 1);
    }

    #[test]
    fn welcome_on_connect() {
        let mut h = Hub::new(cfg());
        h.connect(cid(1), ip(), 0).unwrap();
        let v = json_of(&drain(&mut h)[0]);
        assert_eq!(v["t"], json!("welcome"));
        assert_eq!(v["id"], json!(cid(1).hex()));
        assert_eq!(v["stun"], json!(["stun:example.invalid:3478"]));
    }

    #[test]
    fn caps_reject_without_growing() {
        let mut h = Hub::new(HubConfig {
            max_connections: 1,
            per_ip: 1,
            ..cfg()
        });
        h.connect(cid(1), ip(), 0).unwrap();
        assert_eq!(h.connect(cid(2), ip(), 0), Err(Full));
        assert_eq!(
            h.connect(cid(3), "198.51.100.9".parse().unwrap(), 0),
            Err(Full)
        );
        assert_eq!(h.stats().connections, 1);

        let mut h = Hub::new(HubConfig {
            max_swarms: 1,
            max_manifests: 1,
            max_sessions_per_conn: 1,
            ..cfg()
        });
        h.set_manifests([mid(1), mid(2)]);
        let a = cid(1);
        let b = cid(2);
        let c = cid(3);
        h.connect(a, ip(), 0).unwrap();
        h.connect(b, "203.0.113.6".parse().unwrap(), 0).unwrap();
        h.connect(c, "203.0.113.7".parse().unwrap(), 0).unwrap();
        settle(&mut h);
        join(&mut h, a, mid(1), r#"["webrtc"]"#);
        join(&mut h, b, mid(1), r#"["webrtc"]"#);
        join(&mut h, c, mid(1), r#"["webrtc"]"#);
        settle(&mut h);
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"join","manifests":["{}"],"transports":["webrtc"]}}"#,
                ids::encode(&mid(2))
            ),
            1,
        );
        let v = sends(&drain(&mut h));
        assert!(v
            .iter()
            .any(|(_, m)| m["code"] == json!("too-many-manifests")));
        assert_eq!(h.stats().swarms, 1);

        let mut h = Hub::new(HubConfig {
            max_swarms: 1,
            ..cfg()
        });
        h.set_manifests([mid(1), mid(2)]);
        h.connect(cid(1), ip(), 0).unwrap();
        settle(&mut h);
        join(&mut h, cid(1), mid(1), r#"["webrtc"]"#);
        settle(&mut h);
        h.handle_text(
            cid(1),
            &format!(
                r#"{{"t":"join","manifests":["{}"],"transports":["webrtc"]}}"#,
                ids::encode(&mid(2))
            ),
            1,
        );
        let v = sends(&drain(&mut h));
        assert!(v.iter().any(|(_, m)| m["code"] == json!("too-many-swarms")));
        assert_eq!(h.stats().swarms, 1);

        let mut h = Hub::new(HubConfig {
            max_sessions_per_conn: 1,
            ..cfg()
        });
        let (a, b) = pair(&mut h);
        let c = cid(4);
        h.connect(c, "203.0.113.8".parse().unwrap(), 0).unwrap();
        settle(&mut h);
        join(&mut h, c, mid(1), r#"["webrtc"]"#);
        settle(&mut h);
        let offer = |to: ConnId, n: u8| {
            format!(
                r#"{{"t":"offer","to":"{to}","session":"{s}","transport":"webrtc","sdp":"v=0"}}"#,
                to = to.hex(),
                s = sid(n),
            )
        };
        h.handle_text(a, &offer(b, 1), 5);
        settle(&mut h);
        h.handle_text(a, &offer(c, 2), 6);
        let v = sends(&drain(&mut h));
        assert!(v
            .iter()
            .any(|(_, m)| m["code"] == json!("too-many-sessions")));
        assert_eq!(h.stats().sessions, 1);
    }

    #[test]
    fn unknown_transport_is_ignored_and_uppercase_is_rejected() {
        let mut h = Hub::new(cfg());
        let (a, b) = pair(&mut h);
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"join","manifests":["{}"],"transports":["webrtc","other"]}}"#,
                ids::encode(&mid(1))
            ),
            1,
        );
        let swarm = sends(&drain(&mut h));
        assert!(swarm.iter().all(|(_, m)| m["code"].is_null()));
        // B's view of A, after A widened nothing new: still webrtc and quic, no "other".
        h.handle_text(
            b,
            &format!(
                r#"{{"t":"join","manifests":["{}"],"transports":["webrtc"]}}"#,
                ids::encode(&mid(1))
            ),
            2,
        );
        let swarm = sends(&drain(&mut h));
        let peers = &swarm[0].1["peers"];
        let row = peers
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == json!(a.hex()))
            .unwrap();
        assert_eq!(row["transports"], json!(["quic", "webrtc"]));

        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{b}","session":"{s}","transport":"other","sdp":"v=0"}}"#,
                b = b.hex(),
                s = sid(3),
            ),
            3,
        );
        assert!(drain(&mut h).is_empty());
        assert_eq!(h.stats().sessions, 0);

        h.handle_text(a, r#"{"t":"OFFER"}"#, 4);
        let v = sends(&drain(&mut h));
        assert_eq!(v[0].1["code"], json!("bad-message"));
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{B}","session":"{s}","transport":"webrtc","sdp":"v=0"}}"#,
                B = b.hex().to_ascii_uppercase(),
                s = sid(4),
            ),
            5,
        );
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("bad-message"));
        assert_eq!(h.stats().sessions, 0);
    }

    #[test]
    fn offer_targets_and_a_third_peer_cannot_inject() {
        let mut h = Hub::new(cfg());
        let (a, b) = pair(&mut h);
        let c = cid(3);
        h.connect(c, "203.0.113.9".parse().unwrap(), 0).unwrap();
        settle(&mut h);
        // C joined nothing, so it shares no manifest.
        let session = sid(7);
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{a}","session":"{session}","transport":"webrtc","sdp":"v=0"}}"#
            ),
            1,
        );
        assert!(drain(&mut h).is_empty(), "offer to self is dropped");
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{c}","session":"{session}","transport":"webrtc","sdp":"v=0"}}"#,
                c = c.hex(),
            ),
            2,
        );
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("no-such-peer"));
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{}","session":"{session}","transport":"webrtc","sdp":"v=0"}}"#,
                cid(9).hex(),
            ),
            3,
        );
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("no-such-peer"));
        assert_eq!(h.stats().sessions, 0);

        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{b}","session":"{session}","transport":"webrtc","sdp":"v=0"}}"#,
                b = b.hex(),
            ),
            4,
        );
        settle(&mut h);
        for t in ["answer", "ice", "bye"] {
            let body = if t == "ice" {
                format!(r#"{{"t":"ice","session":"{session}","candidate":"x"}}"#)
            } else if t == "answer" {
                format!(
                    r#"{{"t":"answer","session":"{session}","transport":"webrtc","sdp":"v=1"}}"#
                )
            } else {
                format!(r#"{{"t":"bye","session":"{session}"}}"#)
            };
            h.handle_text(c, &body, 5);
            let v = sends(&drain(&mut h));
            assert_eq!(v[0].1["code"], json!("no-such-session"), "{t}");
            assert_eq!(v.len(), 1, "nothing relayed for {t}");
        }
        assert_eq!(h.stats().sessions, 1, "the session was not stored for C");
    }

    #[test]
    fn quic_rewrite_private_and_public() {
        let mut h = Hub::new(cfg());
        let (a, b) = pair(&mut h);
        let cases = [
            ("10.1.2.3:4000", "203.0.113.5:4000"),
            ("127.0.0.1:9", "203.0.113.5:9"),
            ("100.64.1.2:9", "203.0.113.5:9"),
            ("8.8.8.8:4000", "8.8.8.8:4000"),
            ("198.51.100.9:4000", "198.51.100.9:4000"),
        ];
        for (i, (addr, expect)) in cases.iter().enumerate() {
            let session = sid(20 + i as u8);
            h.handle_text(
                a,
                &format!(
                    r#"{{"t":"offer","to":"{b}","session":"{session}","transport":"quic","fingerprint":"{fp}","addr":"{addr}"}}"#,
                    b = b.hex(),
                    fp = ids::encode(&[7u8; 32]),
                ),
                10 + i as u64,
            );
            let v = sends(&drain(&mut h));
            assert_eq!(v[0].1["addr"], json!(expect), "{addr}");
            assert!(v[0].1.get("to").is_none());
            // free the single-session pressure; default allows 8, so also bye
            h.handle_text(a, &format!(r#"{{"t":"bye","session":"{session}"}}"#), 30);
            settle(&mut h);
        }
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{b}","session":"{s}","transport":"webrtc","sdp":"v=0","addr":"1.2.3.4:9"}}"#,
                b = b.hex(),
                s = sid(40),
            ),
            40,
        );
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("bad-message"));
    }

    #[test]
    fn relay_that_does_not_fit_is_peer_busy_and_the_target_stays() {
        let mut h = Hub::new(HubConfig {
            outbound_bytes: 800,
            ..cfg()
        });
        let (a, b) = pair(&mut h);
        // Fill B's queue with its own swarm reply and do not drain the bytes.
        h.handle_text(
            b,
            &format!(
                r#"{{"t":"join","manifests":["{}"],"transports":["webrtc"]}}"#,
                ids::encode(&mid(1))
            ),
            1,
        );
        let queued: usize = drain(&mut h)
            .iter()
            .map(|o| match o {
                Output::Send { text, .. } => text.len(),
                Output::Close { .. } => 0,
            })
            .sum();
        assert!(
            queued > 0 && queued < 800,
            "swarm stays under the cap, queued {queued}"
        );
        let sdp = "x".repeat(900);
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{b}","session":"{s}","transport":"webrtc","sdp":"{sdp}"}}"#,
                b = b.hex(),
                s = sid(5),
            ),
            2,
        );
        let outs = drain(&mut h);
        assert!(outs.iter().all(|o| !matches!(o, Output::Close { .. })));
        let v = sends(&outs);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].0, a);
        assert_eq!(v[0].1["code"], json!("peer-busy"));
        assert_eq!(h.stats().sessions, 0);
        assert_eq!(h.stats().connections, 2);
    }

    #[test]
    fn join_replies_that_do_not_fit_close_the_sender() {
        let mut h = Hub::new(HubConfig {
            outbound_bytes: 80,
            stun: Vec::new(),
            ..cfg()
        });
        h.set_manifests([mid(1)]);
        h.connect(cid(1), ip(), 0).unwrap();
        settle(&mut h);
        join(&mut h, cid(1), mid(1), r#"["webrtc"]"#);
        let outs = drain(&mut h);
        assert!(outs
            .iter()
            .any(|o| matches!(o, Output::Close { conn } if *conn == cid(1))));
        assert_eq!(h.stats().connections, 0);
        assert_eq!(h.stats().swarms, 0);
    }

    #[test]
    fn rate_idle_invalid_and_disconnect() {
        let mut h = Hub::new(HubConfig {
            rate_burst: 2,
            rate_per_sec: 2,
            idle_ms: 60_000,
            ..cfg()
        });
        h.set_manifests([mid(1)]);
        let a = cid(1);
        let b = cid(2);
        h.connect(a, ip(), 0).unwrap();
        h.connect(b, "203.0.113.6".parse().unwrap(), 0).unwrap();
        settle(&mut h);
        join(&mut h, a, mid(1), r#"["webrtc"]"#);
        join(&mut h, b, mid(1), r#"["webrtc"]"#);
        settle(&mut h);
        let offer = format!(
            r#"{{"t":"offer","to":"{b}","session":"{s}","transport":"webrtc","sdp":"v=0"}}"#,
            b = b.hex(),
            s = sid(1),
        );
        h.handle_text(a, &offer, 1_000);
        settle(&mut h);
        // Two tokens refilled by the 1000ms jump above were consumed by join?
        // Joins were at t=0 inside `join`, which uses now=0. Connect burst is 2,
        // both joins consumed tokens at t=0. The offer is at t=1000.
        // Make the over-rate obvious with fresh messages at one timestamp.
        h.handle_text(a, r#"{"t":"nope"}"#, 5_000);
        h.handle_text(a, r#"{"t":"nope"}"#, 5_000);
        let third = drain(&mut h);
        assert!(third.iter().any(|o| matches!(o, Output::Send { .. })));
        h.handle_text(a, r#"{"t":"nope"}"#, 5_000);
        let outs = drain(&mut h);
        assert!(outs
            .iter()
            .any(|o| matches!(o, Output::Close { conn } if *conn == a)));
        let bye = sends(&outs);
        assert!(bye.iter().any(|(c, m)| *c == b && m["t"] == json!("bye")));
        assert_eq!(h.stats().sessions, 0);
        assert_eq!(h.stats().connections, 1);

        let mut h = Hub::new(cfg());
        let (a, b) = pair(&mut h);
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{b}","session":"{s}","transport":"webrtc","sdp":"v=0"}}"#,
                b = b.hex(),
                s = sid(2),
            ),
            0,
        );
        settle(&mut h);
        h.handle_invalid(a, 1);
        let outs = drain(&mut h);
        assert!(outs.iter().any(|o| matches!(o, Output::Close { .. })));
        assert!(sends(&outs).iter().any(|(_, m)| m["t"] == json!("bye")));
        assert_eq!(h.stats().swarms, 1, "B is still a member");

        h.disconnect(b, 2);
        assert!(drain(&mut h)
            .iter()
            .all(|o| !matches!(o, Output::Close { .. })));
        assert_eq!(h.stats().connections, 0);
        assert_eq!(h.stats().swarms, 0);

        let mut h = Hub::new(cfg());
        h.connect(cid(1), ip(), 0).unwrap();
        settle(&mut h);
        h.handle_timeout(59_999);
        assert!(drain(&mut h).is_empty());
        h.handle_timeout(60_000);
        assert!(matches!(drain(&mut h)[0], Output::Close { .. }));
    }

    #[test]
    fn session_expires_and_ice_stops_at_the_cap() {
        let mut h = Hub::new(HubConfig {
            max_ice: 2,
            ..cfg()
        });
        let (a, b) = pair(&mut h);
        let session = sid(3);
        h.handle_text(
            a,
            &format!(
                r#"{{"t":"offer","to":"{b}","session":"{session}","transport":"webrtc","sdp":"v=0"}}"#,
                b = b.hex(),
            ),
            1_000,
        );
        settle(&mut h);
        for i in 0..3 {
            h.handle_text(
                a,
                &format!(r#"{{"t":"ice","session":"{session}","candidate":"c{i}"}}"#),
                1_100,
            );
        }
        let ice = sends(&drain(&mut h));
        assert_eq!(ice.len(), 2, "the third ice is ignored");
        let long = "c".repeat(1025);
        h.handle_text(
            a,
            &format!(r#"{{"t":"ice","session":"{session}","candidate":"{long}"}}"#),
            1_200,
        );
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("bad-message"));
        h.handle_timeout(1_000 + 30_000);
        let outs = sends(&drain(&mut h));
        assert!(outs.iter().any(|(c, m)| *c == a && m["t"] == json!("bye")));
        assert!(outs.iter().any(|(c, m)| *c == b && m["t"] == json!("bye")));
        assert_eq!(h.stats().sessions, 0);
    }

    #[test]
    fn swarm_window_is_deterministic_and_excludes_self() {
        let mut h = Hub::new(cfg());
        h.set_manifests([mid(1)]);
        for n in 1..=3 {
            h.connect(cid(n), format!("203.0.113.{n}").parse().unwrap(), 0)
                .unwrap();
        }
        settle(&mut h);
        for n in 1..=3 {
            join(&mut h, cid(n), mid(1), r#"["webrtc"]"#);
            settle(&mut h);
        }
        h.handle_text(
            cid(1),
            &format!(
                r#"{{"t":"join","manifests":["{}"],"transports":["webrtc"]}}"#,
                ids::encode(&mid(1))
            ),
            5,
        );
        let v = sends(&drain(&mut h));
        let peers = v[0].1["peers"].as_array().unwrap();
        assert!(peers.iter().all(|p| p["id"] != json!(cid(1).hex())));
        // members [cid(2), cid(3)], start = 1 % 2 = 1 → cid(3), cid(2)
        assert_eq!(peers[0]["id"], json!(cid(3).hex()));
        assert_eq!(peers[1]["id"], json!(cid(2).hex()));
    }

    #[test]
    fn unknown_manifest_and_mixed_join() {
        let mut h = Hub::new(cfg());
        h.set_manifests([mid(1)]);
        h.connect(cid(1), ip(), 0).unwrap();
        settle(&mut h);
        h.handle_text(
            cid(1),
            &format!(
                r#"{{"t":"join","manifests":["{}","{}"],"transports":["webrtc","other"]}}"#,
                ids::encode(&mid(9)),
                ids::encode(&mid(1)),
            ),
            1,
        );
        let v = sends(&drain(&mut h));
        assert!(v.iter().any(|(_, m)| m["code"] == json!("unknown-manifest")
            && m["manifest"] == json!(ids::encode(&mid(9)))));
        assert!(v.iter().any(|(_, m)| m["t"] == json!("swarm")));
        assert_eq!(h.stats().swarms, 1);
        h.handle_text(cid(1), "not json", 2);
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("bad-message"));
        h.handle_text(cid(1), r#"{"t":"offer"}"#, 3);
        assert_eq!(h.stats().sessions, 0);
    }

    #[test]
    fn duplicate_session_is_bad_message_and_answer_is_once() {
        let mut h = Hub::new(cfg());
        let (a, b) = pair(&mut h);
        let session = sid(8);
        let offer = format!(
            r#"{{"t":"offer","to":"{b}","session":"{session}","transport":"webrtc","sdp":"v=0"}}"#,
            b = b.hex(),
        );
        h.handle_text(a, &offer, 1);
        settle(&mut h);
        h.handle_text(a, &offer, 2);
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("bad-message"));
        let answer =
            format!(r#"{{"t":"answer","session":"{session}","transport":"webrtc","sdp":"v=1"}}"#);
        h.handle_text(b, &answer, 3);
        let first = sends(&drain(&mut h));
        assert_eq!(first[0].0, a);
        assert_eq!(first[0].1["from"], json!(b.hex()));
        assert!(first[0].1.get("to").is_none());
        h.handle_text(b, &answer, 4);
        assert!(drain(&mut h).is_empty(), "a second answer is not relayed");
        h.handle_text(a, &answer, 5);
        assert_eq!(sends(&drain(&mut h))[0].1["code"], json!("no-such-session"));
    }
}
