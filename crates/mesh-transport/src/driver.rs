//! The mesh-core loop shared by the native peer and the browser peer.
//!
//! `poll_transmit` runs only when the transport can take one message of
//! `send_limit` bytes. A message already pulled that the transport refuses
//! closes that session. `Unavailable` (Urgent only) becomes an HTTP fetch.

use std::collections::BTreeMap;

use index_format::{ChunkId, ManifestId, MemStore, SignedManifest, VerifyingKey};
use mesh_core::wire::Msg;
use mesh_core::{Event, Mesh, MeshConfig, Priority, SessionId};

use crate::capacity::capacity_admitted;
use crate::seed::{self, Seed};

/// One peer's mesh, its in-flight requests, and the HTTP seed policy.
pub struct Drive {
    pub mesh: Mesh<MemStore>,
    key: VerifyingKey,
    chunk_size: u32,
    /// Requests we sent, so a session close can re-want what was in flight.
    sent: BTreeMap<(SessionId, u64), ChunkId>,
    seed: Seed,
    fetches: Vec<ChunkId>,
}

impl Drive {
    pub fn new(cfg: MeshConfig, key: VerifyingKey, seed: [u8; 32]) -> Self {
        Drive {
            mesh: Mesh::new(cfg, MemStore::new(), seed),
            key,
            chunk_size: 0,
            sent: BTreeMap::new(),
            seed: Seed::production(),
            fetches: Vec::new(),
        }
    }

    pub fn add_manifest(&mut self, m: &SignedManifest, now: u64) -> mesh_core::Result<ManifestId> {
        if let Ok(man) = m.verify(&self.key) {
            self.chunk_size = man.chunk_size;
        }
        let id = self.mesh.add_manifest(m, &self.key, now)?;
        self.drain(now);
        Ok(id)
    }

    pub fn open_session(&mut self, now: u64, cap: usize) -> mesh_core::Result<SessionId> {
        if !capacity_admitted(cap) {
            return Err(mesh_core::Error::CapacityTooSmall);
        }
        self.mesh.open_session(now, cap)
    }

    pub fn on_message(&mut self, sid: SessionId, bytes: &[u8], now: u64) {
        if let Ok(msg) = Msg::decode(bytes) {
            match msg {
                Msg::Data {
                    req,
                    offset,
                    total,
                    bytes,
                } if total > 0 && offset.saturating_add(bytes.len() as u64) >= total => {
                    self.sent.remove(&(sid, req));
                }
                Msg::Reject { req, .. } | Msg::Cancel { req } => {
                    self.sent.remove(&(sid, req));
                }
                _ => {}
            }
        }
        self.mesh.handle_message(sid, bytes, now);
        self.drain(now);
    }

    /// Pull at most one message per session that `can` accepts.
    ///
    /// `push` returning `Err` means the message was already pulled and the
    /// channel refused it: that session is closed.
    pub fn pump(
        &mut self,
        now: u64,
        mut can: impl FnMut(SessionId, usize) -> bool,
        mut push: impl FnMut(SessionId, &[u8]) -> Result<(), ()>,
    ) {
        self.drain(now);
        let sids = self.mesh.sessions_with_output();
        for sid in sids {
            let Some(limit) = self.mesh.send_limit(sid) else {
                continue;
            };
            if !can(sid, limit) {
                continue;
            }
            let Some(msg) = self.mesh.poll_transmit(sid, now) else {
                continue;
            };
            self.note_out(sid, &msg);
            if push(sid, &msg).is_err() {
                self.close_transport(sid, now);
            }
        }
        self.drain(now);
    }

    pub fn close_transport(&mut self, sid: SessionId, now: u64) {
        let roots = self.take_inflight(sid);
        self.mesh.close_session(sid, now);
        self.rewant(roots, now);
        self.drain(now);
    }

    pub fn tick(&mut self, now: u64) {
        if self.mesh.poll_timeout().is_some_and(|t| t <= now) {
            self.mesh.handle_timeout(now);
        }
        let due = self.seed.take_due(now);
        for root in due {
            let _ = self.mesh.want(root, Priority::Urgent, now);
        }
        self.drain(now);
    }

    pub fn take_fetches(&mut self) -> Vec<ChunkId> {
        std::mem::take(&mut self.fetches)
    }

    /// `Err` is a failed fetch (status, a too-long body, or a bad chunk).
    /// `content_length` above `chunk_size` is a failure even with an empty body.
    pub fn fetch_done(
        &mut self,
        root: ChunkId,
        content_length: Option<u64>,
        body: Result<Vec<u8>, ()>,
        now: u64,
    ) {
        let next = match body {
            Ok(bytes) if seed::body_within_chunk(self.chunk_size, content_length, bytes.len()) => {
                match self.mesh.insert_chunk(bytes, now) {
                    Ok(_) => self.seed.on_success(&root),
                    Err(_) => self.seed.on_failure(root, now),
                }
            }
            _ => self.seed.on_failure(root, now),
        };
        if let Some(next) = next {
            self.fetches.push(next);
        }
        self.drain(now);
    }

    pub fn chunk_size(&self) -> u32 {
        self.chunk_size
    }

    fn note_out(&mut self, sid: SessionId, bytes: &[u8]) {
        if let Ok(Msg::Request { req, root }) = Msg::decode(bytes) {
            self.sent.insert((sid, req), ChunkId(root));
        }
    }

    fn take_inflight(&mut self, sid: SessionId) -> Vec<ChunkId> {
        let roots: Vec<ChunkId> = self
            .sent
            .iter()
            .filter(|((s, _), _)| *s == sid)
            .map(|(_, r)| *r)
            .collect();
        self.sent.retain(|(s, _), _| *s != sid);
        roots
    }

    fn rewant(&mut self, roots: Vec<ChunkId>, now: u64) {
        for r in roots {
            if !self.mesh.holds(&r) {
                let _ = self.mesh.want(r, Priority::Urgent, now);
            }
        }
    }

    fn drain(&mut self, now: u64) {
        while let Some(ev) = self.mesh.poll_event() {
            match ev {
                Event::Unavailable { root } => {
                    if let Some(root) = self.seed.on_unavailable(root) {
                        self.fetches.push(root);
                    }
                }
                Event::SessionClosed { session, .. } => {
                    let roots = self.take_inflight(session);
                    self.rewant(roots, now);
                }
                Event::ManifestReceived { bytes, .. } => {
                    if let Ok(m) = SignedManifest::from_bytes(bytes) {
                        let _ = self.add_manifest(&m, now);
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use index_format::{
        build_segments, chunk_root, verify_chunk, BuildConfig, Entry, Manifest, Record, SigningKey,
    };

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn rec(i: u64) -> Record {
        let mut h = [0u8; 20];
        h[..8].copy_from_slice(&i.to_le_bytes());
        Record {
            identifier: format!("item{i:06}"),
            infohash: h,
            title: format!("title {i}"),
            size: 1000 + i,
            mediatype: "texts".into(),
            collections: vec!["opensource".into()],
        }
    }

    fn fixture() -> (SignedManifest, MemStore, Vec<ChunkId>) {
        let mut store = MemStore::new();
        let segs = build_segments(
            BuildConfig {
                chunk_size: 16 * 1024,
                max_entries: 1_000_000,
            },
            1,
            (0..4).map(|i| Entry::Live(rec(i))),
            &mut store,
        )
        .unwrap();
        let mut m = Manifest::genesis(key().verifying_key().to_bytes(), 16 * 1024, 1_700_000_000);
        m.segments = segs;
        let signed = m.sign(&key()).unwrap();
        let roots: Vec<ChunkId> = signed
            .verify(&key().verifying_key())
            .unwrap()
            .chunk_refs()
            .map(|c| c.root)
            .collect();
        (signed, store, roots)
    }

    #[test]
    fn backpressure_does_not_pull_and_a_refused_pull_closes() {
        let (m, _, _) = fixture();
        let vk = key().verifying_key();
        let mut d = Drive::new(MeshConfig::default(), vk, [1; 32]);
        d.add_manifest(&m, 0).unwrap();
        let sid = d.open_session(0, 1 << 20).unwrap();
        let mut pulled = false;
        d.pump(
            0,
            |_, _| false,
            |_, _| {
                pulled = true;
                Ok(())
            },
        );
        assert!(!pulled);
        assert!(d.mesh.sessions_with_output().contains(&sid));

        d.pump(0, |_, _| true, |_, _| Err(()));
        assert!(d.mesh.session_stats(sid).is_none());
    }

    #[test]
    fn two_peers_trade_a_chunk_through_the_driver() {
        let (manifest, store, roots) = fixture();
        let root = roots[0];
        let vk = key().verifying_key();
        let mut a = Drive::new(MeshConfig::default(), vk, [1; 32]);
        let mut b = Drive::new(MeshConfig::default(), vk, [2; 32]);
        a.add_manifest(&manifest, 0).unwrap();
        b.add_manifest(&manifest, 0).unwrap();
        let bytes = store.get(&root).unwrap().to_vec();
        a.mesh.store_mut().insert(root, bytes.clone());
        a.mesh.mark_have([root], 0);
        b.mesh.want(root, Priority::Background, 0).unwrap();
        let sa = a.open_session(0, 1 << 20).unwrap();
        let sb = b.open_session(0, 1 << 20).unwrap();

        let mut now = 0u64;
        let mut q_ab: Vec<Vec<u8>> = Vec::new();
        let mut q_ba: Vec<Vec<u8>> = Vec::new();
        for _ in 0..40 {
            a.pump(
                now,
                |_, _| true,
                |_, msg| {
                    q_ab.push(msg.to_vec());
                    Ok(())
                },
            );
            b.pump(
                now,
                |_, _| true,
                |_, msg| {
                    q_ba.push(msg.to_vec());
                    Ok(())
                },
            );
            for msg in q_ab.drain(..) {
                b.on_message(sb, &msg, now);
            }
            for msg in q_ba.drain(..) {
                a.on_message(sa, &msg, now);
            }
            now += 100;
            a.tick(now);
            b.tick(now);
            if b.mesh.holds(&root) {
                break;
            }
        }
        assert!(b.mesh.holds(&root), "chunk moved");
        let got = b.mesh.store().get(&root).unwrap();
        assert_eq!(&got[..], &bytes[..]);
        let man = manifest.verify(&vk).unwrap();
        let cref = man.chunk_refs().find(|c| c.root == root).unwrap();
        verify_chunk(cref, 16 * 1024, &got).unwrap();
        assert_eq!(chunk_root(&got), root);
        assert!(a.mesh.session_stats(sa).unwrap().chunks_up >= 1);
        assert!(b.mesh.session_stats(sb).unwrap().chunks_down >= 1);
        assert!(
            a.take_fetches().is_empty(),
            "a background want does not fetch"
        );
    }

    #[test]
    fn urgent_unavailable_fetches_once_and_a_long_body_rearms() {
        let (manifest, _, roots) = fixture();
        let root = roots[0];
        let mut d = Drive::new(MeshConfig::default(), key().verifying_key(), [3; 32]);
        d.add_manifest(&manifest, 0).unwrap();
        d.mesh.want(root, Priority::Urgent, 0).unwrap();
        // No peer. The unavailable timer is 2000ms.
        d.tick(2_000);
        let fetches = d.take_fetches();
        assert_eq!(fetches, vec![root]);
        d.fetch_done(root, Some(d.chunk_size() as u64 + 1), Ok(Vec::new()), 2_000);
        d.tick(2_000 + 4_999);
        assert!(d.take_fetches().is_empty());
        d.tick(2_000 + 5_000);
        // want() re-arms; Unavailable waits another unavailable_after_ms.
        d.tick(2_000 + 5_000 + 2_000);
        assert_eq!(d.take_fetches(), vec![root]);
    }
}
