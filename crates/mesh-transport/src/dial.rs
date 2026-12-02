//! Who offers. Client rules only; the hub does not know them.
//!
//! The mesh-session table is keyed by the remote connection id.
//!
//! When only A reconnects, A is assigned a new connection id and B keeps its
//! id. A's table still has the session under B's unchanged id. B has no entry
//! for A's new id, so B offers. A answers that offer with `bye`. One `bye`,
//! no second mesh session.

use std::collections::{BTreeMap, BTreeSet};

use crate::ids::ConnId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerKind {
    /// Always offers `webrtc`.
    Browser,
    /// Offers `quic` when the target listed it, otherwise `webrtc`.
    Native,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Webrtc,
    Quic,
}

impl Transport {
    pub fn as_str(self) -> &'static str {
        match self {
            Transport::Webrtc => "webrtc",
            Transport::Quic => "quic",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "webrtc" => Some(Transport::Webrtc),
            "quic" => Some(Transport::Quic),
            _ => None,
        }
    }
}

/// One row of a `swarm` message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteView {
    pub id: ConnId,
    pub transports: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialAction {
    Offer {
        to: ConnId,
        session: [u8; 16],
        transport: Transport,
    },
    Answer {
        session: [u8; 16],
        transport: Transport,
    },
    /// `bye` for this signalling session. It may be our own (glare) or theirs.
    Bye { session: [u8; 16] },
}

#[derive(Clone, Debug)]
enum Slot {
    /// We offered and the mesh session is not up.
    Out {
        session: [u8; 16],
        #[allow(dead_code)]
        transport: Transport,
    },
    /// We are answering and the mesh session is not up.
    In {
        session: [u8; 16],
        #[allow(dead_code)]
        transport: Transport,
    },
    /// A mesh session is up, keyed by the remote connection id.
    Open { session: [u8; 16] },
}

impl Slot {
    fn session(&self) -> [u8; 16] {
        match self {
            Slot::Out { session, .. } | Slot::In { session, .. } | Slot::Open { session } => {
                *session
            }
        }
    }

    fn is_open(&self) -> bool {
        matches!(self, Slot::Open { .. })
    }

    fn is_signalling(&self) -> bool {
        !self.is_open()
    }
}

/// Pure dialer. No sockets. `offer` false is the test hook that only answers,
/// so a browser can be the WebRTC answerer while the native peer offers.
pub struct Dialer {
    local: ConnId,
    kind: PeerKind,
    offer: bool,
    max_mesh: usize,
    max_signalling: usize,
    table: BTreeMap<ConnId, Slot>,
    seq: u64,
}

impl Dialer {
    pub fn new(local: ConnId, kind: PeerKind, offer: bool) -> Self {
        Dialer {
            local,
            kind,
            offer,
            max_mesh: 64,
            max_signalling: 8,
            table: BTreeMap::new(),
            seq: 1,
        }
    }

    pub fn local(&self) -> ConnId {
        self.local
    }

    pub fn mesh_sessions(&self) -> usize {
        self.table.values().filter(|s| s.is_open()).count()
    }

    pub fn contains(&self, remote: ConnId) -> bool {
        self.table.contains_key(&remote)
    }

    /// Install an already-open mesh session keyed by `remote`.
    pub fn note_open(&mut self, remote: ConnId) {
        let session = self.next_session();
        self.table.insert(remote, Slot::Open { session });
    }

    /// The signalling socket reconnected. The local id changes. Mesh sessions
    /// stay keyed by the remote id they already had; pending handshakes die
    /// with the socket.
    pub fn reconnect(&mut self, new_local: ConnId) {
        self.local = new_local;
        self.table.retain(|_, s| s.is_open());
    }

    /// Forget a remote when its mesh session or handshake ends.
    pub fn forget(&mut self, remote: ConnId) {
        self.table.remove(&remote);
    }

    pub fn on_swarm(&mut self, peers: &[RemoteView]) -> Vec<DialAction> {
        if !self.offer {
            return Vec::new();
        }
        let mut out = Vec::new();
        for p in peers {
            if self.table.contains_key(&p.id) {
                continue;
            }
            if self.mesh_sessions() >= self.max_mesh || self.signalling() >= self.max_signalling {
                break;
            }
            let transport = self.pick(p);
            let session = self.next_session();
            self.table.insert(p.id, Slot::Out { session, transport });
            out.push(DialAction::Offer {
                to: p.id,
                session,
                transport,
            });
        }
        out
    }

    /// An offer arrived from `from`.
    pub fn on_offer(
        &mut self,
        from: ConnId,
        session: [u8; 16],
        transport: Transport,
    ) -> Vec<DialAction> {
        match self.table.get(&from).cloned() {
            Some(Slot::Open { .. }) => vec![DialAction::Bye { session }],
            Some(Slot::Out { session: ours, .. }) => {
                if self.local < from {
                    // Lower id keeps its offer. The other side byes its own.
                    Vec::new()
                } else {
                    self.table.insert(from, Slot::In { session, transport });
                    vec![
                        DialAction::Bye { session: ours },
                        DialAction::Answer { session, transport },
                    ]
                }
            }
            Some(Slot::In { .. }) => vec![DialAction::Bye { session }],
            None => {
                if self.mesh_sessions() >= self.max_mesh {
                    return vec![DialAction::Bye { session }];
                }
                self.table.insert(from, Slot::In { session, transport });
                vec![DialAction::Answer { session, transport }]
            }
        }
    }

    /// A relayed `bye`. An already-open mesh session ignores it.
    /// Returns true when a pending handshake was dropped.
    pub fn on_bye(&mut self, session: [u8; 16]) -> bool {
        let found = self
            .table
            .iter()
            .find(|(_, s)| s.session() == session)
            .map(|(id, s)| (*id, s.is_open()));
        if let Some((id, open)) = found {
            if open {
                return false;
            }
            self.table.remove(&id);
            return true;
        }
        false
    }

    /// The data channel or QUIC stream is up. The slot stays keyed by `remote`.
    pub fn commit(&mut self, remote: ConnId) {
        if let Some(slot) = self.table.get(&remote) {
            let session = slot.session();
            self.table.insert(remote, Slot::Open { session });
        }
    }

    fn signalling(&self) -> usize {
        self.table.values().filter(|s| s.is_signalling()).count()
    }

    fn pick(&self, peer: &RemoteView) -> Transport {
        match self.kind {
            PeerKind::Browser => Transport::Webrtc,
            PeerKind::Native => {
                if peer.transports.iter().any(|t| t == "quic") {
                    Transport::Quic
                } else {
                    Transport::Webrtc
                }
            }
        }
    }

    fn next_session(&mut self) -> [u8; 16] {
        let n = self.seq;
        self.seq = self.seq.wrapping_add(1);
        let mut s = [0u8; 16];
        s[8..].copy_from_slice(&n.to_be_bytes());
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cid(n: u8) -> ConnId {
        let mut b = [0u8; 16];
        b[15] = n;
        ConnId(b)
    }

    fn view(id: ConnId, transports: &[&str]) -> RemoteView {
        RemoteView {
            id,
            transports: transports.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn session_of(a: &DialAction) -> [u8; 16] {
        match a {
            DialAction::Offer { session, .. }
            | DialAction::Answer { session, .. }
            | DialAction::Bye { session } => *session,
        }
    }

    #[test]
    fn one_sided_reconnect_b_offers_and_a_byes() {
        let id_a = cid(1);
        let id_b = cid(2);
        let mut a = Dialer::new(id_a, PeerKind::Native, true);
        let mut b = Dialer::new(id_b, PeerKind::Native, true);
        a.note_open(id_b);
        b.note_open(id_a);
        assert_eq!(a.mesh_sessions(), 1);
        assert_eq!(b.mesh_sessions(), 1);

        let id_a2 = cid(3);
        a.reconnect(id_a2);
        // A still holds the session under B's unchanged id.
        assert!(a.contains(id_b));
        assert_eq!(a.mesh_sessions(), 1);
        // B has no entry for A's new id.
        assert!(!b.contains(id_a2));
        assert!(b.contains(id_a), "B's table is still keyed by the old id");

        let offers = b.on_swarm(&[view(id_a2, &["quic", "webrtc"])]);
        assert_eq!(offers.len(), 1, "B is the side that offers");
        let DialAction::Offer {
            to,
            session,
            transport,
        } = offers[0]
        else {
            panic!("offer");
        };
        assert_eq!(to, id_a2);
        assert_eq!(transport, Transport::Quic);

        // A does not offer: B's id already keys the mesh session.
        assert!(a.on_swarm(&[view(id_b, &["quic"])]).is_empty());

        let reply = a.on_offer(id_b, session, transport);
        assert_eq!(reply, vec![DialAction::Bye { session }]);
        assert_eq!(a.mesh_sessions(), 1, "no second mesh session");
        assert!(a.contains(id_b));
        assert!(!a.contains(id_a2));
    }

    #[test]
    fn glare_keeps_the_lower_connection_id() {
        let low = cid(1);
        let high = cid(2);
        let mut a = Dialer::new(low, PeerKind::Native, true);
        let mut b = Dialer::new(high, PeerKind::Native, true);
        let a_offer = a.on_swarm(&[view(high, &["webrtc"])]);
        let b_offer = b.on_swarm(&[view(low, &["webrtc"])]);
        let a_sess = session_of(&a_offer[0]);
        let b_sess = session_of(&b_offer[0]);

        let a_reply = a.on_offer(high, b_sess, Transport::Webrtc);
        let b_reply = b.on_offer(low, a_sess, Transport::Webrtc);
        assert!(a_reply.is_empty(), "the lower id keeps its offer");
        assert_eq!(
            b_reply,
            vec![
                DialAction::Bye { session: b_sess },
                DialAction::Answer {
                    session: a_sess,
                    transport: Transport::Webrtc,
                },
            ]
        );
    }

    #[test]
    fn browser_answers_when_it_does_not_offer_and_native_picks_quic() {
        let mut browser = Dialer::new(cid(1), PeerKind::Browser, false);
        let mut native = Dialer::new(cid(2), PeerKind::Native, true);
        assert!(browser
            .on_swarm(&[view(cid(2), &["quic", "webrtc"])])
            .is_empty());
        let offer = native.on_swarm(&[view(cid(1), &["webrtc"])]);
        assert!(matches!(
            offer[0],
            DialAction::Offer {
                transport: Transport::Webrtc,
                ..
            }
        ));
        let q = native.on_swarm(&[view(cid(9), &["quic"])]);
        assert!(matches!(
            q[0],
            DialAction::Offer {
                transport: Transport::Quic,
                ..
            }
        ));
        let ans = browser.on_offer(cid(2), session_of(&offer[0]), Transport::Webrtc);
        assert!(matches!(ans[0], DialAction::Answer { .. }));
        browser.commit(cid(2));
        assert_eq!(browser.mesh_sessions(), 1);
    }

    #[test]
    fn both_sides_reconnecting_can_open_another_session() {
        let mut a = Dialer::new(cid(1), PeerKind::Native, true);
        let mut b = Dialer::new(cid(2), PeerKind::Native, true);
        a.note_open(cid(2));
        b.note_open(cid(1));
        a.reconnect(cid(3));
        b.reconnect(cid(4));
        // Each old key is someone else's previous id. The new ids are free.
        assert!(!a.on_swarm(&[view(cid(4), &["quic"])]).is_empty());
        assert!(!b.on_swarm(&[view(cid(3), &["quic"])]).is_empty());
    }

    #[test]
    fn a_connected_bye_does_not_drop_the_mesh_session() {
        let mut a = Dialer::new(cid(1), PeerKind::Native, true);
        a.note_open(cid(2));
        let session = match a.table.get(&cid(2)) {
            Some(Slot::Open { session }) => *session,
            _ => panic!("open"),
        };
        assert!(!a.on_bye(session));
        assert_eq!(a.mesh_sessions(), 1);
    }
}
