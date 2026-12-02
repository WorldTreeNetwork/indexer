//! mesh-core suite. Runs natively (`cargo test -p mesh-core`) and on
//! wasm32-unknown-unknown under wasm-bindgen-test-runner (`scripts/test-wasm.sh`).

mod common;

use common::*;
use index_format::*;
use mesh_core::wire::{self, Msg, Snapshot};
use mesh_core::Error;
use mesh_core::*;
use sha2::Digest as _;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

const CAP: usize = 1 << 20;

/// A: every chunk of one segment; B: nothing. Returns (net, manifest, segs).
fn pair(
    cfg_a: MeshConfig,
    cfg_b: MeshConfig,
    records: u64,
) -> (Net<MemStore>, SignedManifest, Vec<SegmentDesc>) {
    let mut full = MemStore::new();
    let segs = segments(&mut full, CS, 1, 0, records, 1_000_000);
    let m = sign(&genesis(CS, segs.clone()));
    let mut a = mesh_with(cfg_a, 1, full);
    let mut b = mesh_with(cfg_b, 2, MemStore::new());
    a.add_manifest(&m, &key().verifying_key(), 0).unwrap();
    b.add_manifest(&m, &key().verifying_key(), 0).unwrap();
    a.mark_have(roots(&segs), 0);
    (Net::new(vec![a, b]), m, segs)
}

fn want_all<S: ChunkSource + ChunkSink>(
    net: &mut Net<S>,
    p: usize,
    rs: &[ChunkId],
    prio: Priority,
) {
    for r in rs {
        net.peers[p].want(*r, prio, net.now).unwrap();
    }
}

// ------------------------------------------------------------------- codec

#[test]
fn codec_round_trips_every_message() {
    let d = [9u8; 32];
    let msgs = [
        Msg::Hello {
            version: 1,
            max_recv: 65536,
            nonce: [1; 8],
            manifest: Some(([2; 32], 7)),
        },
        Msg::Hello {
            version: 1,
            max_recv: 16384,
            nonce: [1; 8],
            manifest: None,
        },
        Msg::Advertise {
            id: [3; 32],
            sequence: 300,
        },
        Msg::HaveSnapshot {
            digest: d,
            nchunks: 20,
            body: Snapshot::List(vec![0, 5, 19]),
        },
        Msg::HaveSnapshot {
            digest: d,
            nchunks: 20,
            body: Snapshot::Bitmap(vec![1, 2, 3]),
        },
        Msg::HaveDelta {
            digest: d,
            set: vec![1, 2],
            clear: vec![],
        },
        Msg::HaveRequest { digest: d },
        Msg::Request {
            req: 1,
            root: [4; 32],
        },
        Msg::Cancel { req: 1 << 40 },
        Msg::Data {
            req: 2,
            offset: 1024,
            total: 16384,
            bytes: vec![7; 100],
        },
        Msg::Reject {
            req: 3,
            reason: wire::R_BUSY,
        },
        Msg::ManifestRequest {
            req: 4,
            id: [5; 32],
        },
        Msg::ManifestData {
            req: 4,
            offset: 0,
            total: 3,
            bytes: vec![1, 2, 3],
        },
    ];
    for (i, m) in msgs.iter().enumerate() {
        let b = m.encode();
        assert_eq!(b[0], [1, 1, 2, 3, 3, 4, 5, 6, 7, 8, 9, 10, 11][i]);
        assert_eq!(&Msg::decode(&b).unwrap(), m);
    }
    assert_eq!(Msg::decode(&[0x41, 1, 2]).unwrap(), Msg::Extension(0x41));
}

#[test]
fn codec_rejects_malformed() {
    let req = Msg::Request {
        req: 1,
        root: [4; 32],
    }
    .encode();
    let bad: Vec<Vec<u8>> = vec![
        vec![],
        vec![0x0C],
        vec![0x07, 0x80, 0x00], // overlong varint
        vec![0x07, 0x01, 0x00], // trailing byte
        req[..10].to_vec(),     // truncated
        vec![0x09, 0x01, 0x05], // unknown reject reason
        vec![
            0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0,
        ], // empty delta
        vec![
            0x07, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02,
        ], // > 64 bits
    ];
    for b in bad {
        assert!(Msg::decode(&b).is_err(), "{b:?}");
    }
    // Index list with a zero delta (not strictly ascending).
    let mut b = vec![0x03];
    b.extend_from_slice(&[9; 32]);
    b.extend_from_slice(&[20, 1, 2, 3, 0]);
    assert!(Msg::decode(&b).is_err());
}

#[test]
fn snapshot_size_limit_is_exact() {
    assert_eq!(wire::MAX_SEGMENT_CHUNKS, 130_776);
    let n = wire::MAX_SEGMENT_CHUNKS as u64;
    let m = Msg::HaveSnapshot {
        digest: [0; 32],
        nchunks: n,
        body: Snapshot::Bitmap(vec![0xff; (n as usize).div_ceil(8)]),
    };
    assert_eq!(m.encode().len(), wire::MIN_RECV);
    let m = Msg::HaveSnapshot {
        digest: [0; 32],
        nchunks: n + 1,
        body: Snapshot::Bitmap(vec![0xff; (n as usize + 1).div_ceil(8)]),
    };
    assert_eq!(m.encode().len(), wire::MIN_RECV + 1);
}

#[test]
fn bitmap_bit_order_is_lsb_first() {
    // Peer holding chunks 0 and 9 of a 12-chunk segment sends a bitmap 0x01 0x02
    // only if the list is not smaller; check the decode side directly instead.
    let (mut net, _m, segs) = pair(cfg(), cfg(), 2500);
    let n = segs[0].chunks.len();
    assert!(n >= 10 && !n.is_multiple_of(8), "{n}");
    let l = net.connect(0, 1, CAP);
    net.pump();
    // A holds everything, so its snapshot is a bitmap with every bit set and zero padding.
    let snap = net
        .log
        .iter()
        .find_map(|(_, t, m)| {
            (*t == 1 && m[0] == wire::T_SNAPSHOT).then(|| Msg::decode(m).unwrap())
        })
        .unwrap();
    match snap {
        Msg::HaveSnapshot {
            body: Snapshot::Bitmap(b),
            nchunks,
            ..
        } => {
            assert_eq!(nchunks as usize, n);
            assert_eq!(b.len(), n.div_ceil(8));
            assert!(b[..n / 8].iter().all(|&x| x == 0xff));
            if n % 8 != 0 {
                assert_eq!(b[n / 8], (1u8 << (n % 8)) - 1, "padding bits zero");
            }
        }
        other => panic!("{other:?}"),
    }
    let _ = l;
}

// --------------------------------------------------------------- acceptance

/// Spec: two in-memory peers sync a segment and reject a corrupted chunk.
#[test]
fn two_peers_sync_a_segment_and_reject_a_corrupted_chunk() {
    let mut full = MemStore::new();
    let segs = segments(&mut full, CS, 1, 0, 600, 1_000_000);
    assert_eq!(segs.len(), 1);
    let m = sign(&genesis(CS, segs.clone()));
    let man = m.verify(&key().verifying_key()).unwrap();
    let all = roots(&segs);
    let x = all[all.len() / 2];

    // A holds every chunk but X; C holds every chunk with X corrupted.
    let mut a_store = full.clone();
    a_store.remove(&x);
    let mut c_store = full.clone();
    let mut bad = full.get(&x).unwrap().to_vec();
    bad[100] ^= 0xff;
    c_store.insert(x, bad);

    let vk = key().verifying_key();
    let mut a = mesh_with(cfg(), 1, a_store);
    let mut b = mesh_with(cfg(), 2, MemStore::new());
    let mut c = mesh_with(cfg(), 3, c_store);
    for p in [&mut a, &mut b, &mut c] {
        p.add_manifest(&m, &vk, 0).unwrap();
    }
    a.mark_have(all.iter().copied().filter(|r| *r != x), 0);
    c.mark_have(all.iter().copied(), 0);
    let mut net = Net::new(vec![a, b, c]);
    let _ab = net.connect(1, 0, CAP);
    let bc = net.connect(1, 2, CAP);
    want_all(&mut net, 1, &all, Priority::Background);

    let done = net.run_until(100, 60_000, |n| {
        all.iter().filter(|r| *r != &x).all(|r| n.peers[1].holds(r))
    });
    assert!(done);
    let evs = net.events(1);
    let c_sid = net.sid(bc, 0);
    assert!(
        evs.contains(&Event::ChunkCorrupt {
            session: c_sid,
            root: x
        }),
        "{evs:?}"
    );
    assert!(!net.peers[1].holds(&x));
    assert!(
        net.peers[1].store().get(&x).is_none(),
        "corrupt bytes never stored"
    );

    // A obtains X (e.g. over HTTP) and announces it; B fetches it from A.
    let good = full.get(&x).unwrap().to_vec();
    net.peers[0].insert_chunk(good, net.now).unwrap();
    assert!(net.run_until(100, 30_000, |n| n.peers[1].holds(&x)));

    let store = net.peers[1].store();
    for r in &all {
        let bytes = store.get(r).expect("every chunk");
        let cref = man.chunk_refs().find(|c| c.root == *r).unwrap();
        verify_chunk(cref, CS, &bytes).unwrap();
    }
    let ix = Index::open(man.clone(), store);
    assert_eq!(
        ix.get("item000123").unwrap().unwrap().identifier,
        "item000123"
    );
    assert_eq!(ix.get("item000599").unwrap().unwrap().size, 1599);
    let st = net.peers[1].session_stats(c_sid).unwrap();
    assert_eq!(st.corrupt, 1);
}

/// Spec: deterministic replay; the digest is pinned and equal native/wasm.
#[test]
fn deterministic_replay_digest() {
    let run = || {
        let (mut net, _m, segs) = pair(cfg(), cfg(), 300);
        net.connect(1, 0, CAP);
        want_all(&mut net, 1, &roots(&segs), Priority::Background);
        let all = roots(&segs);
        assert!(net.run_until(50, 30_000, |n| all.iter().all(|r| n.peers[1].holds(r))));
        net.events(0);
        net.events(1);
        hex(&net.trace.clone().finalize())
    };
    let d1 = run();
    assert_eq!(d1, run());
    println!("replay digest {d1}");
    assert_eq!(d1, REPLAY_DIGEST);
}

const REPLAY_DIGEST: &str = "882bf7340880e5df9fcbb4aa47199d7abe0e9dbb0e11eb97a803116ec1114896";

// --------------------------------------------------------------- handshake

#[test]
fn send_limit_before_and_after_hello() {
    let (mut net, _m, _segs) = pair(cfg(), cfg(), 50);
    let l = net.connect(0, 1, CAP);
    let sa = net.sid(l, 0);
    assert_eq!(net.peers[0].send_limit(sa), Some(16 * 1024));
    net.pump();
    assert_eq!(net.peers[0].send_limit(sa), Some(CAP));
    // Capacity caps max_recv; below 16 KiB is refused.
    assert_eq!(
        net.peers[0].open_session(0, 1000),
        Err(Error::CapacityTooSmall)
    );
}

#[test]
fn hello_rules() {
    let mut m = mesh_with(cfg(), 1, MemStore::new());
    let hello = |mr: u64, n: u8| {
        Msg::Hello {
            version: 1,
            max_recv: mr,
            nonce: [n; 8],
            manifest: None,
        }
        .encode()
    };
    // Out of range limit.
    let s = m.open_session(0, CAP).unwrap();
    m.handle_message(s, &hello(2 << 20, 1), 0);
    // First message not Hello.
    let s2 = m.open_session(0, CAP).unwrap();
    m.handle_message(s2, &Msg::Cancel { req: 1 }.encode(), 0);
    // Second Hello.
    let s3 = m.open_session(0, CAP).unwrap();
    m.handle_message(s3, &hello(16384, 1), 0);
    m.handle_message(s3, &hello(16384, 1), 0);
    // Wrong version.
    let s4 = m.open_session(0, CAP).unwrap();
    m.handle_message(
        s4,
        &Msg::Hello {
            version: 2,
            max_recv: 16384,
            nonce: [1; 8],
            manifest: None,
        }
        .encode(),
        0,
    );
    let mut evs = Vec::new();
    while let Some(e) = m.poll_event() {
        evs.push(e);
    }
    assert_eq!(
        closed(&evs),
        vec![
            CloseReason::Protocol("Hello max_recv out of range"),
            CloseReason::Protocol("first message must be Hello"),
            CloseReason::Protocol("second Hello"),
            CloseReason::Unsupported
        ]
    );
}

#[test]
fn self_connection_is_refused() {
    let m = mesh_with(cfg(), 1, MemStore::new());
    let mut net = Net::new(vec![m]);
    let sa = net.peers[0].open_session(0, CAP).unwrap();
    let sb = net.peers[0].open_session(0, CAP).unwrap();
    net.links.push(Link {
        ends: [(0, sa), (0, sb)],
        q: Default::default(),
        hold: [false; 2],
        mute: [false; 2],
    });
    net.pump();
    let evs = net.events(0);
    assert!(
        closed(&evs).contains(&CloseReason::SelfConnection),
        "{evs:?}"
    );
}

#[test]
fn malformed_input_closes_only_that_session() {
    let (mut net, _m, _s) = pair(cfg(), cfg(), 50);
    let l1 = net.connect(0, 1, CAP);
    let l2 = net.connect(0, 1, CAP);
    net.pump();
    let s = net.sid(l1, 0);
    net.peers[0].handle_message(s, &[0x07, 0x80, 0x00], net.now);
    net.peers[0].handle_message(s, &Msg::Cancel { req: 1 }.encode(), net.now); // ignored: closed
    let evs = net.events(0);
    assert_eq!(closed(&evs), vec![CloseReason::Protocol("overlong varint")]);
    assert!(net.peers[0].send_limit(net.sid(l2, 0)).is_some());
    // Oversized message.
    let s2 = net.sid(l2, 0);
    let big = vec![0x41u8; (1 << 20) + 1];
    net.peers[0].handle_message(s2, &big, net.now);
    assert_eq!(
        closed(&net.events(0)),
        vec![CloseReason::Protocol("message larger than max_recv")]
    );
}

// ----------------------------------------------------------------- ordering

#[test]
fn ordering_violations_close_the_session() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 50);
    let digest = segment_digest(&segs[0].chunks);
    let n = segs[0].chunks.len() as u64;
    let root = segs[0].chunks[0].root.0;
    let cases: Vec<(Vec<Vec<u8>>, &str)> = vec![
        (
            vec![
                Msg::Request { req: 5, root }.encode(),
                Msg::Request { req: 5, root }.encode(),
            ],
            "request id did not increase",
        ),
        (
            vec![Msg::Cancel { req: 9 }.encode()],
            "Cancel for an unseen request",
        ),
        (
            vec![Msg::HaveDelta {
                digest,
                set: vec![0],
                clear: vec![],
            }
            .encode()],
            "delta without a completed snapshot",
        ),
        (
            vec![
                Msg::HaveSnapshot {
                    digest,
                    nchunks: n,
                    body: Snapshot::List(vec![0]),
                }
                .encode(),
                Msg::HaveDelta {
                    digest,
                    set: vec![n],
                    clear: vec![],
                }
                .encode(),
            ],
            "delta index past the segment",
        ),
        (
            vec![Msg::HaveSnapshot {
                digest,
                nchunks: n,
                body: Snapshot::Bitmap(vec![0xff; (n as usize).div_ceil(8)]),
            }
            .encode()],
            "bitmap padding bits set",
        ),
        (
            vec![Msg::Data {
                req: 1,
                offset: 0,
                total: 10,
                bytes: vec![1],
            }
            .encode()],
            "reply to an unallocated request",
        ),
    ];
    assert!(!n.is_multiple_of(8), "fixture must have padding bits");
    for (msgs, why) in cases {
        let s = net.peers[1].open_session(net.now, CAP).unwrap();
        let h = Msg::Hello {
            version: 1,
            max_recv: 16384,
            nonce: [0xEE; 8],
            manifest: None,
        }
        .encode();
        net.peers[1].handle_message(s, &h, net.now);
        for m in msgs {
            net.peers[1].handle_message(s, &m, net.now);
        }
        let evs = net.events(1);
        assert_eq!(closed(&evs), vec![CloseReason::Protocol(why)], "{why}");
    }
}

#[test]
fn non_contiguous_fragment_closes_the_session() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 50);
    let l = net.connect(1, 0, CAP);
    net.pump();
    let r = segs[0].chunks[0].root;
    net.links[l].hold[0] = true; // hold B's inbound... B is end 0
    net.peers[1].want(r, Priority::Urgent, net.now).unwrap();
    net.pump();
    // B has sent Request 1; feed it a fragment at the wrong offset.
    let s = net.sid(l, 0);
    net.peers[1].handle_message(
        s,
        &Msg::Data {
            req: 1,
            offset: 1024,
            total: CS as u64,
            bytes: vec![0; 10],
        }
        .encode(),
        net.now,
    );
    assert_eq!(
        closed(&net.events(1)),
        vec![CloseReason::Protocol("fragment not contiguous")]
    );
}

// ------------------------------------------------------------- availability

#[test]
fn sparse_availability_is_an_index_list() {
    let mut full = MemStore::new();
    let segs = segments(&mut full, CS, 1, 0, 9000, 1_000_000);
    let n = segs[0].chunks.len();
    assert!(n > 40, "{n}");
    let m = sign(&genesis(CS, segs.clone()));
    let mut a = mesh_with(cfg(), 1, full);
    let mut b = mesh_with(cfg(), 2, MemStore::new());
    a.add_manifest(&m, &key().verifying_key(), 0).unwrap();
    b.add_manifest(&m, &key().verifying_key(), 0).unwrap();
    a.mark_have(roots(&segs).into_iter().take(3), 0);
    let mut net = Net::new(vec![a, b]);
    net.connect(0, 1, CAP);
    net.pump();
    let snap = net
        .log
        .iter()
        .find(|(_, t, m)| *t == 1 && m[0] == wire::T_SNAPSHOT)
        .unwrap();
    assert!(
        matches!(Msg::decode(&snap.2).unwrap(), Msg::HaveSnapshot { body: Snapshot::List(ref ix), .. } if ix == &vec![0, 1, 2])
    );
    assert!(snap.2.len() < 1 + 32 + 3 + 1 + n.div_ceil(8));
}

#[test]
fn segment_size_limit_at_add_manifest() {
    let mut m = mesh_with(cfg(), 1, MemStore::new());
    let vk = key().verifying_key();
    assert_eq!(
        m.add_manifest(&synthetic(CS, wire::MAX_SEGMENT_CHUNKS + 1), &vk, 0),
        Err(Error::SegmentTooLarge)
    );
    let ok = synthetic(CS, wire::MAX_SEGMENT_CHUNKS);
    m.add_manifest(&ok, &vk, 0).unwrap();
    // A full holder's snapshot of that segment is exactly 16 KiB.
    let man = ok.verify(&vk).unwrap();
    m.mark_have(man.chunk_refs().map(|c| c.root), 0);
    let s = m.open_session(0, CAP).unwrap();
    let _hello = m.poll_transmit(s, 0).unwrap();
    let snap = m.poll_transmit(s, 0).unwrap();
    assert_eq!(snap[0], wire::T_SNAPSHOT);
    assert_eq!(snap.len(), wire::MIN_RECV);
}

/// C1: B adopts D after ignoring A's snapshot; A's deltas are in flight when B's
/// HaveRequest reaches A. The session stays open and B converges.
#[test]
fn adoption_after_an_ignored_snapshot() {
    for readd in [false, true] {
        let mut full = MemStore::new();
        let segs = segments(&mut full, CS, 1, 0, 2500, 1_000_000);
        let m = sign(&genesis(CS, segs.clone()));
        let all = roots(&segs);
        assert!(all.len() > 8);
        let vk = key().verifying_key();
        let mut a = mesh_with(cfg(), 1, full);
        let mut b = mesh_with(cfg(), 2, MemStore::new());
        a.add_manifest(&m, &vk, 0).unwrap();
        a.mark_have(all[..3].iter().copied(), 0);
        let mid = if readd { Some(m.id()) } else { None };
        if readd {
            b.add_manifest(&m, &vk, 0).unwrap();
        }
        let mut net = Net::new(vec![a, b]);
        let l = net.connect(0, 1, CAP); // end 0 = A, end 1 = B
        net.pump();
        if let Some(id) = mid {
            // B removes D after A's snapshot was applied.
            net.peers[1].remove_manifest(&id, net.now);
        }
        // A's later change produces a delta; hold A→B delivery.
        net.links[l].hold[1] = true;
        net.peers[0].mark_have(all[3..6].iter().copied(), net.now);
        net.pump(); // the delta is queued toward B
                    // Hold B→A too so B's HaveRequest arrives late.
        net.links[l].hold[0] = true;
        net.peers[1].add_manifest(&m, &vk, net.now).unwrap();
        net.pump();
        // Deliver A's delta to B first (B has an outstanding HaveRequest: ignored).
        net.links[l].hold[1] = false;
        net.pump();
        // Another change, another delta, still before A sees the request.
        net.peers[0].mark_have(all[6..8].iter().copied(), net.now);
        net.pump();
        net.links[l].hold[0] = false;
        net.pump();
        let evs = net.events(1);
        assert!(closed(&evs).is_empty(), "readd={readd}: {evs:?}");
        // B's view now equals A's holding: B can fetch exactly chunks 0..8 from A.
        for r in &all {
            net.peers[1]
                .want(*r, Priority::Background, net.now)
                .unwrap();
        }
        net.run_until(100, 20_000, |_| false);
        for (i, r) in all.iter().enumerate() {
            assert_eq!(net.peers[1].holds(r), i < 8, "readd={readd} chunk {i}");
        }
    }
}

#[test]
fn withdrawal_without_readd_empties_the_view() {
    let (mut net, m, segs) = pair(cfg(), cfg(), 200);
    net.connect(1, 0, CAP);
    net.pump();
    net.peers[0].remove_manifest(&m.id(), net.now);
    net.pump();
    // B wants a chunk: A no longer advertises it, so no request goes out.
    let r = segs[0].chunks[0].root;
    net.peers[1].want(r, Priority::Urgent, net.now).unwrap();
    net.tick(2500);
    let evs = net.events(1);
    assert!(evs.contains(&Event::Unavailable { root: r }), "{evs:?}");
    assert!(!net
        .log
        .iter()
        .any(|(_, t, m)| *t == 1 && m[0] == wire::T_REQUEST));
}

#[test]
fn peers_on_different_manifest_versions() {
    let vk = key().verifying_key();
    let mut full = MemStore::new();
    let base = segments(&mut full, CS, 1, 0, 200, 1_000_000);
    let m1s = genesis(CS, base.clone());
    let m1 = sign(&m1s);
    let delta = segments(&mut full, CS, 2, 200, 260, 1_000_000);
    let mut segs2 = base.clone();
    segs2.extend(delta.clone());
    let m2 = sign(&m1s.successor(m1.id(), segs2, 1_764_600_000));
    // A on M1 holding base; B on M2 holding everything.
    let mut a = mesh_with(cfg(), 1, MemStore::new());
    let mut b = mesh_with(cfg(), 2, full);
    a.add_manifest(&m1, &vk, 0).unwrap();
    b.add_manifest(&m2, &vk, 0).unwrap();
    b.mark_have(roots(&base).into_iter().chain(roots(&delta)), 0);
    let mut net = Net::new(vec![a, b]);
    net.connect(0, 1, CAP);
    net.pump();
    let evs = net.events(0);
    assert!(evs
        .iter()
        .any(|e| matches!(e, Event::PeerManifest { id, .. } if *id == m2.id())));
    // A fetches a base chunk.
    let r0 = base[0].chunks[0].root;
    net.peers[0].want(r0, Priority::Urgent, net.now).unwrap();
    assert!(net.run_until(50, 5000, |n| n.peers[0].holds(&r0)));
    // A adopts M2 on the open session and fetches a delta chunk.
    net.peers[0].add_manifest(&m2, &vk, net.now).unwrap();
    let rd = delta[0].chunks[0].root;
    net.peers[0].want(rd, Priority::Urgent, net.now).unwrap();
    assert!(net.run_until(50, 5000, |n| n.peers[0].holds(&rd)));
    assert!(closed(&net.events(0)).is_empty());
}

// ------------------------------------------------------------- scheduling

#[test]
fn in_flight_limit_per_session() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 2500);
    let l = net.connect(1, 0, CAP);
    net.pump();
    let all = roots(&segs);
    assert!(all.len() > 8);
    net.links[l].hold[1] = true; // A does not receive requests
    want_all(&mut net, 1, &all, Priority::Background);
    net.pump();
    let reqs = net.links[l].q[1]
        .iter()
        .filter(|m| m[0] == wire::T_REQUEST)
        .count();
    assert_eq!(reqs, 4);
}

#[test]
fn trickling_peer_cannot_stall_fallback() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 100);
    let l = net.connect(1, 0, CAP);
    net.pump();
    let r = segs[0].chunks[0].root;
    net.links[l].mute[1] = true; // A never sends on its own
    net.peers[1].want(r, Priority::Urgent, net.now).unwrap();
    net.pump();
    // Feed one 1 KiB fragment just before each progress timeout.
    let s = net.sid(l, 0);
    let mut off = 0u64;
    let full = net.peers[0].store().get(&r).unwrap();
    let mut got = Vec::new();
    for _ in 0..3 {
        net.tick(4900);
        net.peers[1].handle_message(
            s,
            &Msg::Data {
                req: 1,
                offset: off,
                total: CS as u64,
                bytes: full[off as usize..off as usize + 1024].to_vec(),
            }
            .encode(),
            net.now,
        );
        off += 1024;
        got.extend(net.events(1));
    }
    assert!(got.contains(&Event::Unavailable { root: r }), "{got:?}");
    // Embedder inserts the verified chunk: request cancelled, later bytes wasted.
    net.peers[1].insert_chunk(full.to_vec(), net.now).unwrap();
    net.pump();
    assert!(net
        .log
        .iter()
        .any(|(_, t, m)| *t == 1 && *m == Msg::Cancel { req: 1 }.encode()));
    let before = net.peers[1].session_stats(s).unwrap();
    net.peers[1].handle_message(
        s,
        &Msg::Data {
            req: 1,
            offset: off,
            total: CS as u64,
            bytes: vec![0; 1024],
        }
        .encode(),
        net.now,
    );
    let after = net.peers[1].session_stats(s).unwrap();
    assert_eq!(after.wasted - before.wasted, 1024);
    assert_eq!(after.corrupt, 0);
    assert!(closed(&net.events(1)).is_empty());
}

#[test]
fn rejecting_preferred_peer_cannot_absorb_retries() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 100);
    let r = segs[0].chunks[0].root;
    let digest = segment_digest(&segs[0].chunks);
    let n = segs[0].chunks.len() as u64;
    // X: a scripted peer on B that advertises every chunk and rejects busy.
    let x = net.peers[1].open_session(0, CAP).unwrap();
    net.peers[1].handle_message(
        x,
        &Msg::Hello {
            version: 1,
            max_recv: CAP as u64,
            nonce: [0xAB; 8],
            manifest: None,
        }
        .encode(),
        0,
    );
    net.peers[1].handle_message(
        x,
        &Msg::HaveSnapshot {
            digest,
            nchunks: n,
            body: Snapshot::List((0..n).collect()),
        }
        .encode(),
        0,
    );
    let mut x_requests = 0;
    let drain_x = |net: &mut Net<MemStore>, x_requests: &mut u32| {
        while let Some(m) = net.peers[1].poll_transmit(x, net.now) {
            if let Ok(Msg::Request { req, .. }) = Msg::decode(&m) {
                *x_requests += 1;
                net.peers[1].handle_message(
                    x,
                    &Msg::Reject {
                        req,
                        reason: wire::R_BUSY,
                    }
                    .encode(),
                    net.now,
                );
            }
        }
    };
    net.peers[1].want(r, Priority::Background, 0).unwrap();
    drain_x(&mut net, &mut x_requests);
    assert_eq!(x_requests, 1);
    // A (slower, but serving) connects; B gets the chunk from A within the backoff.
    net.connect(1, 0, CAP);
    for _ in 0..40 {
        net.tick(100);
        drain_x(&mut net, &mut x_requests);
    }
    assert!(net.peers[1].holds(&r));
    assert_eq!(x_requests, 1, "no immediate retry to the rejecting peer");
}

// ------------------------------------------------------- budgets / uploads

#[test]
fn chunk_sizes_at_the_budget_boundary() {
    let vk = key().verifying_key();
    let mut m = mesh_with(cfg(), 1, MemStore::new());
    let huge = sign(&genesis(16 << 20, vec![]));
    assert_eq!(m.add_manifest(&huge, &vk, 0), Err(Error::ChunkTooLarge));
    let mut big = cfg();
    big.download_budget = 16 << 20;
    big.upload_budget = 16 << 20;
    let mut m = mesh_with(big, 1, MemStore::new());
    m.add_manifest(&huge, &vk, 0).unwrap();

    // Mixed 256 KiB and 1 MiB manifests at a 2 MiB download budget.
    let mut full = MemStore::new();
    let small = segments(&mut full, 256 << 10, 1, 0, 80, 10);
    let large = segments(&mut full, 1 << 20, 1, 1000, 1020, 10);
    let ms = sign(&genesis(256 << 10, small.clone()));
    let ml = sign(&genesis(1 << 20, large.clone()));
    let mut ca = cfg();
    ca.download_budget = 2 << 20;
    ca.per_session_inflight = 64;
    let mut a = mesh_with(cfg(), 1, full);
    let mut b = mesh_with(ca, 2, MemStore::new());
    for p in [&mut a, &mut b] {
        p.add_manifest(&ms, &vk, 0).unwrap();
        p.add_manifest(&ml, &vk, 0).unwrap();
    }
    let all: Vec<ChunkId> = roots(&large).into_iter().chain(roots(&small)).collect();
    a.mark_have(all.iter().copied(), 0);
    let mut net = Net::new(vec![a, b]);
    net.connect(1, 0, CAP);
    net.pump();
    for r in &all {
        net.peers[1].want(*r, Priority::Urgent, net.now).unwrap();
        assert!(net.peers[1].reservations().0 <= 2 << 20);
    }
    let mut max = net.peers[1].reservations().0;
    let done = net.run_until(10, 30_000, |n| {
        let r = n.peers[1].reservations().0;
        assert!(r <= 2 << 20);
        max = max.max(r);
        all.iter().all(|c| n.peers[1].holds(c))
    });
    assert!(done);
    assert_eq!(net.peers[1].reservations(), (0, 0));
    assert_eq!(max, 2 << 20, "the budget fills exactly");
}

#[test]
fn stalled_upload_releases_to_a_polled_contender() {
    let mut ca = cfg();
    ca.upload_budget = CS as u64; // one chunk at a time
    ca.upload_stall_ms = 2000; // below the requester's progress timeout
    let mut full = MemStore::new();
    let segs = segments(&mut full, CS, 1, 0, 200, 1_000_000);
    let m = sign(&genesis(CS, segs.clone()));
    let vk = key().verifying_key();
    let mut a = mesh_with(ca, 1, full);
    a.add_manifest(&m, &vk, 0).unwrap();
    a.mark_have(roots(&segs), 0);
    let mut b1 = mesh_with(cfg(), 2, MemStore::new());
    let mut b2 = mesh_with(cfg(), 3, MemStore::new());
    b1.add_manifest(&m, &vk, 0).unwrap();
    b2.add_manifest(&m, &vk, 0).unwrap();
    let mut net = Net::new(vec![a, b1, b2]);
    let l1 = net.connect(0, 1, 16 * 1024); // small messages: several fragments per chunk
    net.connect(0, 2, 16 * 1024);
    net.pump();
    let r = segs[0].chunks[0].root;
    // B1 requests; A sends one fragment to B1, then the embedder stops polling S1.
    net.peers[1].want(r, Priority::Urgent, net.now).unwrap();
    net.links[l1].mute[0] = true;
    net.pump();
    let s1 = net.sid(l1, 0);
    let f = net.peers[0].poll_transmit(s1, net.now).unwrap();
    assert_eq!(f[0], wire::T_DATA);
    assert_eq!(net.peers[0].reservations().1, CS as u64);
    // B2 requests; A's reservation is full.
    net.peers[2].want(r, Priority::Urgent, net.now).unwrap();
    net.pump();
    assert!(!net.peers[2].holds(&r));
    // After the stall limit, the polled contender gets the released reservation.
    net.tick(2000);
    assert!(net.run_until(100, 3000, |n| n.peers[2].holds(&r)));
    assert_eq!(net.peers[0].reservations().1, 0);
}

#[test]
fn stalled_manifest_upload_releases_the_slot() {
    let vk = key().verifying_key();
    let m = synthetic(CS, 400);
    assert!(m.as_bytes().len() > 16 * 1024, "needs several fragments");
    let mut c = cfg();
    c.upload_stall_ms = 2000;
    let mut a = mesh_with(c, 1, MemStore::new());
    a.add_manifest(&m, &vk, 0).unwrap();
    let mut net = Net::new(vec![
        a,
        mesh_with(cfg(), 2, MemStore::new()),
        mesh_with(cfg(), 3, MemStore::new()),
    ]);
    let l1 = net.connect(0, 1, 16 * 1024);
    let l2 = net.connect(0, 2, 16 * 1024);
    net.pump();
    let (b1s, b2s) = (net.sid(l1, 1), net.sid(l2, 1));
    net.peers[1].request_manifest(b1s, m.id(), net.now).unwrap();
    net.links[l1].mute[0] = true;
    net.pump();
    let s1 = net.sid(l1, 0);
    assert_eq!(
        net.peers[0].poll_transmit(s1, net.now).unwrap()[0],
        wire::T_MANIFEST_DATA
    );
    net.peers[2].request_manifest(b2s, m.id(), net.now).unwrap();
    net.pump();
    assert!(
        !net.events(2)
            .iter()
            .any(|e| matches!(e, Event::ManifestReceived { .. })),
        "slot held by the stalled upload"
    );
    net.tick(2000);
    let got = net.run_until(100, 3000, |n| {
        n.events(2)
            .iter()
            .any(|e| matches!(e, Event::ManifestReceived { bytes, .. } if *bytes == m.as_bytes()))
    });
    assert!(got);
}

#[test]
fn one_blocked_session_does_not_hold_back_another() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 300);
    let mut b2 = mesh_with(cfg(), 3, MemStore::new());
    b2.add_manifest(&sign(&genesis(CS, segs.clone())), &key().verifying_key(), 0)
        .unwrap();
    net.peers.push(b2);
    let l1 = net.connect(0, 1, CAP);
    net.connect(0, 2, CAP);
    net.pump();
    net.links[l1].mute[0] = true;
    let all = roots(&segs);
    want_all(&mut net, 1, &all, Priority::Background);
    want_all(&mut net, 2, &all, Priority::Background);
    assert!(net.run_until(50, 10_000, |n| all.iter().all(|r| n.peers[2].holds(r))));
    assert!(!net.peers[1].holds(&all[0]));
}

// ------------------------------------------------------------------ events

#[test]
fn critical_event_survives_a_full_informational_queue() {
    let mut c = cfg();
    c.max_events = 1;
    let (mut net, _m, segs) = pair(cfg(), c, 2500);
    net.connect(1, 0, CAP);
    let all = roots(&segs);
    want_all(&mut net, 1, &all[1..], Priority::Background);
    assert!(net.run_until(50, 10_000, |n| all[1..].iter().all(|r| n.peers[1].holds(r))));
    // The informational queue is full and has dropped events.
    assert!(net.peers[1].totals().events_dropped > 0);
    net.peers[0].evict(all[0], net.now);
    net.pump();
    net.peers[1]
        .want(all[0], Priority::Urgent, net.now)
        .unwrap();
    net.pump();
    net.tick(2500);
    let evs = net.events(1);
    assert_eq!(
        evs[0],
        Event::Unavailable { root: all[0] },
        "critical first"
    );
}

#[test]
fn repeated_manifest_failure_without_draining() {
    let (mut net, _m, _segs) = pair(cfg(), cfg(), 50);
    let l = net.connect(1, 0, CAP);
    net.pump();
    let s = net.sid(l, 0);
    net.peers[1]
        .request_manifest(s, [0x55; 32], net.now)
        .unwrap();
    net.pump(); // A rejects: manifest not held
    assert_eq!(
        net.peers[1].request_manifest(s, [0x55; 32], net.now),
        Err(Error::EventsPending)
    );
    let evs = net.events(1);
    let fails = evs
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::ManifestFailed {
                    reason: ManifestFailure::Rejected,
                    ..
                }
            )
        })
        .count();
    assert_eq!(fails, 1);
    net.peers[1]
        .request_manifest(s, [0x55; 32], net.now)
        .unwrap();
    // While the download is live the slot is Busy, not EventsPending.
    net.links[l].hold[1] = true;
    net.pump();
    assert_eq!(
        net.peers[1].request_manifest(s, [0x56; 32], net.now),
        Err(Error::Busy)
    );
}

#[test]
fn session_churn_without_draining() {
    let mut c = cfg();
    c.max_sessions = 2;
    let mut m = mesh_with(c, 1, MemStore::new());
    for _ in 0..2 {
        let s = m.open_session(0, CAP).unwrap();
        m.handle_message(s, &[0x00], 0);
    }
    assert_eq!(m.open_session(0, CAP), Err(Error::EventsPending));
    let mut n = 0;
    while let Some(e) = m.poll_event() {
        assert!(matches!(e, Event::SessionClosed { .. }));
        n += 1;
    }
    assert_eq!(n, 2);
    let s = m.open_session(0, CAP).unwrap();
    m.open_session(0, CAP).unwrap();
    assert_eq!(m.open_session(0, CAP), Err(Error::TooManySessions));
    // A core close survives a later embedder close of the same session.
    m.handle_message(s, &[0x00], 0);
    m.close_session(s, 0);
    assert!(matches!(m.poll_event(), Some(Event::SessionClosed { session, .. }) if session == s));
}

#[test]
fn repeated_store_failure_parks_the_chunk() {
    let mut full = MemStore::new();
    let segs = segments(&mut full, CS, 1, 0, 600, 1_000_000);
    let m = sign(&genesis(CS, segs.clone()));
    let vk = key().verifying_key();
    let mut a = Mesh::new(
        cfg(),
        Flaky {
            inner: full,
            fail: false,
        },
        [1; 32],
    );
    let mut b = Mesh::new(
        cfg(),
        Flaky {
            inner: MemStore::new(),
            fail: true,
        },
        [2; 32],
    );
    a.add_manifest(&m, &vk, 0).unwrap();
    b.add_manifest(&m, &vk, 0).unwrap();
    a.mark_have(roots(&segs), 0);
    let mut net = Net::new(vec![a, b]);
    net.connect(1, 0, CAP);
    let r = segs[0].chunks[0].root;
    net.peers[1].want(r, Priority::Background, 0).unwrap();
    net.pump();
    for _ in 0..30 {
        net.tick(500);
    }
    let requests = net
        .log
        .iter()
        .filter(|(_, t, m)| *t == 1 && m[0] == wire::T_REQUEST)
        .count();
    assert_eq!(requests, 1, "no re-download until drained");
    let evs = net.events(1);
    assert_eq!(
        evs.iter()
            .filter(|e| matches!(e, Event::StoreFailed { .. }))
            .count(),
        1
    );
    net.peers[1].store_mut().fail = false;
    assert!(net.run_until(100, 5000, |n| n.peers[1].holds(&r)));
    // insert_chunk store failure is an error, not an event.
    net.peers[1].store_mut().fail = true;
    let r2 = segs[0].chunks[1].root;
    let bytes = net.peers[0].store().inner.get(&r2).unwrap().to_vec();
    assert!(matches!(
        net.peers[1].insert_chunk(bytes, net.now),
        Err(Error::Store(_))
    ));
    assert!(!net
        .events(1)
        .iter()
        .any(|e| matches!(e, Event::StoreFailed { .. })));
}

// --------------------------------------------------------------- manifests

#[test]
fn fetch_a_newer_manifest_and_reject_a_wrong_id() {
    let vk = key().verifying_key();
    let mut full = MemStore::new();
    let base = segments(&mut full, CS, 1, 0, 100, 1_000_000);
    let m1s = genesis(CS, base.clone());
    let m1 = sign(&m1s);
    let delta = segments(&mut full, CS, 2, 100, 150, 1_000_000);
    let mut s2 = base.clone();
    s2.extend(delta.clone());
    let m2 = sign(&m1s.successor(m1.id(), s2, 1_764_600_000));
    let mut a = mesh_with(cfg(), 1, full);
    a.add_manifest(&m2, &vk, 0).unwrap();
    a.mark_have(roots(&base).into_iter().chain(roots(&delta)), 0);
    let mut b = mesh_with(cfg(), 2, MemStore::new());
    b.add_manifest(&m1, &vk, 0).unwrap();
    let mut net = Net::new(vec![a, b]);
    let l = net.connect(1, 0, CAP);
    net.pump();
    let sid = net.sid(l, 0);
    let adv = net.events(1).into_iter().find_map(|e| match e {
        Event::PeerManifest { id, .. } => Some(id),
        _ => None,
    });
    assert_eq!(adv, Some(m2.id()));
    net.peers[1]
        .request_manifest(sid, m2.id(), net.now)
        .unwrap();
    net.pump();
    let bytes = net.events(1).into_iter().find_map(|e| match e {
        Event::ManifestReceived { bytes, .. } => Some(bytes),
        _ => None,
    });
    let got = SignedManifest::from_bytes(bytes.unwrap()).unwrap();
    net.peers[1].add_manifest(&got, &vk, net.now).unwrap();
    let rd = delta[0].chunks[0].root;
    net.peers[1].want(rd, Priority::Urgent, net.now).unwrap();
    assert!(net.run_until(50, 5000, |n| n.peers[1].holds(&rd)));

    // Wrong id: a scripted peer answers a request for M2 with M1's bytes.
    let x = net.peers[1].open_session(net.now, CAP).unwrap();
    net.peers[1].handle_message(
        x,
        &Msg::Hello {
            version: 1,
            max_recv: CAP as u64,
            nonce: [0xCD; 8],
            manifest: None,
        }
        .encode(),
        net.now,
    );
    net.peers[1]
        .request_manifest(x, [0x77; 32], net.now)
        .unwrap();
    let mut req = 0;
    while let Some(m) = net.peers[1].poll_transmit(x, net.now) {
        if let Ok(Msg::ManifestRequest { req: r, .. }) = Msg::decode(&m) {
            req = r;
        }
    }
    let b1 = m1.as_bytes().to_vec();
    net.peers[1].handle_message(
        x,
        &Msg::ManifestData {
            req,
            offset: 0,
            total: b1.len() as u64,
            bytes: b1.clone(),
        }
        .encode(),
        net.now,
    );
    let evs = net.events(1);
    assert!(
        evs.contains(&Event::ManifestFailed {
            session: x,
            id: [0x77; 32],
            reason: ManifestFailure::WrongId
        }),
        "{evs:?}"
    );
    assert_eq!(
        net.peers[1].session_stats(x).unwrap().manifest_wasted,
        b1.len() as u64
    );
}

// -------------------------------------------------------------- accounting

#[test]
fn accounting_matches_transfer() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 400);
    let l = net.connect(1, 0, CAP);
    let all = roots(&segs);
    want_all(&mut net, 1, &all, Priority::Background);
    assert!(net.run_until(50, 30_000, |n| all.iter().all(|r| n.peers[1].holds(r))));
    let (sb, sa) = (net.sid(l, 0), net.sid(l, 1));
    let (b, a) = (
        net.peers[1].session_stats(sb).unwrap(),
        net.peers[0].session_stats(sa).unwrap(),
    );
    assert_eq!(a.up, b.down);
    assert_eq!(b.wasted, 0);
    assert_eq!(b.verified_down, all.len() as u64 * CS as u64);
    assert_eq!(b.chunks_down, all.len() as u64);
    assert_eq!(a.chunks_up, all.len() as u64);
    assert_eq!(net.peers[1].totals().down, b.down);
}

#[test]
fn accounting_for_a_corrupt_chunk() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 100);
    let r = segs[0].chunks[0].root;
    let mut bad = net.peers[0].store().get(&r).unwrap().to_vec();
    bad[0] ^= 1;
    net.peers[0].store_mut().insert(r, bad);
    let l = net.connect(1, 0, CAP);
    net.peers[1].want(r, Priority::Background, 0).unwrap();
    net.pump();
    let b = net.peers[1].session_stats(net.sid(l, 0)).unwrap();
    let a = net.peers[0].session_stats(net.sid(l, 1)).unwrap();
    assert_eq!(
        (b.down, b.wasted, b.verified_down, b.corrupt),
        (CS as u64, CS as u64, 0, 1)
    );
    assert_eq!(a.up, b.down);
}

#[test]
fn accounting_with_cancel_and_timeout() {
    for timeout in [false, true] {
        let (mut net, _m, segs) = pair(cfg(), cfg(), 600);
        let l = net.connect(1, 0, 16 * 1024); // several fragments per chunk
        net.pump();
        let r = segs[0].chunks[0].root;
        net.peers[1].want(r, Priority::Background, net.now).unwrap();
        net.pump();
        // Undo: B got the whole chunk already with prompt delivery. Use a second
        // chunk and hold A→B to cut it off mid-transfer.
        let r2 = segs[0].chunks[1].root;
        net.links[l].hold[0] = true;
        net.peers[1]
            .want(r2, Priority::Background, net.now)
            .unwrap();
        net.pump();
        let queued: Vec<Vec<u8>> = net.links[l].q[0].drain(..).collect();
        let datas: Vec<&Vec<u8>> = queued.iter().filter(|m| m[0] == wire::T_DATA).collect();
        assert!(datas.len() >= 2);
        let sb = net.sid(l, 0);
        // Deliver the first fragment, then end the request.
        net.peers[1].handle_message(sb, datas[0], net.now);
        if timeout {
            net.tick(5000);
        } else {
            net.peers[1].unwant(r2, net.now);
        }
        // Remaining fragments arrive after the end.
        for m in &datas[1..] {
            net.peers[1].handle_message(sb, m, net.now);
        }
        net.links[l].hold[0] = false;
        net.pump();
        let b = net.peers[1].session_stats(sb).unwrap();
        let a = net.peers[0].session_stats(net.sid(l, 1)).unwrap();
        let first = (datas[0].len() - 1 - 1 - 1 - 3) as u64; // header: type, req, offset 0, total (3-byte varint)
        assert_eq!(a.up, b.down, "timeout={timeout}");
        assert_eq!(b.down, 2 * CS as u64);
        assert_eq!(
            b.wasted,
            CS as u64 - first,
            "late fragments wasted once, timeout={timeout}"
        );
        assert_eq!(b.verified_down, CS as u64);
        assert_eq!(b.timeouts, timeout as u64);
    }
}

// ------------------------------------------------------------ owed extras

#[test]
fn hello_limit_below_floor_is_a_protocol_error() {
    let mut m = mesh_with(cfg(), 1, MemStore::new());
    let s = m.open_session(0, CAP).unwrap();
    m.handle_message(
        s,
        &Msg::Hello {
            version: 1,
            max_recv: 16383,
            nonce: [1; 8],
            manifest: None,
        }
        .encode(),
        0,
    );
    assert_eq!(
        closed(&[m.poll_event().unwrap()]),
        vec![CloseReason::Protocol("Hello max_recv out of range")]
    );
}

#[test]
fn cancel_crossing_completion_is_ignored() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 600);
    let l = net.connect(1, 0, CAP);
    net.pump();
    let r = segs[0].chunks[0].root;
    net.peers[1].want(r, Priority::Urgent, net.now).unwrap();
    net.pump();
    assert!(net.peers[1].holds(&r));
    // B's Cancel for the finished request reaches A after A completed it.
    let sa = net.sid(l, 1);
    net.peers[0].handle_message(sa, &Msg::Cancel { req: 1 }.encode(), net.now);
    assert!(closed(&net.events(0)).is_empty());
    let r2 = segs[0].chunks[1].root;
    net.peers[1].want(r2, Priority::Urgent, net.now).unwrap();
    net.pump();
    assert!(net.peers[1].holds(&r2));
}

#[test]
fn wrong_kind_reply_is_waste() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 600);
    let l = net.connect(1, 0, CAP);
    net.pump();
    net.links[l].hold[0] = true;
    net.peers[1]
        .want(segs[0].chunks[0].root, Priority::Urgent, net.now)
        .unwrap();
    net.pump();
    let sb = net.sid(l, 0);
    net.peers[1].handle_message(
        sb,
        &Msg::ManifestData {
            req: 1,
            offset: 0,
            total: 5,
            bytes: vec![1; 5],
        }
        .encode(),
        net.now,
    );
    let st = net.peers[1].session_stats(sb).unwrap();
    assert_eq!(
        (st.manifest_down, st.manifest_wasted, st.corrupt),
        (5, 5, 0)
    );
    assert!(closed(&net.events(1)).is_empty());
}

#[test]
fn upload_rate_limit_paces_data() {
    let mut ca = cfg();
    ca.upload_rate = Some(64 * 1024); // bytes per second
    let (mut net, _m, segs) = pair(ca, cfg(), 2500);
    net.connect(1, 0, CAP);
    let all = roots(&segs);
    want_all(&mut net, 1, &all, Priority::Background);
    net.pump();
    let t0 = net.now;
    assert!(net.run_until(100, 120_000, |n| all.iter().all(|r| n.peers[1].holds(r))));
    let bytes = all.len() as u64 * CS as u64;
    // Bucket starts with one second of tokens; the rest at the configured rate.
    assert!(
        net.now - t0 >= (bytes.saturating_sub(64 * 1024)) * 1000 / (64 * 1024) - 1000,
        "{} ms",
        net.now - t0
    );
}

#[test]
fn holder_remove_and_readd_with_changed_holdings() {
    let (mut net, m, segs) = pair(cfg(), cfg(), 2500);
    net.connect(1, 0, CAP);
    net.pump();
    let all = roots(&segs);
    let vk = key().verifying_key();
    net.peers[0].remove_manifest(&m.id(), net.now);
    for r in &all[2..] {
        net.peers[0].evict(*r, net.now);
    }
    net.peers[0].add_manifest(&m, &vk, net.now).unwrap();
    net.pump();
    want_all(&mut net, 1, &all, Priority::Background);
    net.run_until(100, 10_000, |_| false);
    for (i, r) in all.iter().enumerate() {
        assert_eq!(net.peers[1].holds(r), i < 2, "chunk {i}");
    }
    assert!(closed(&net.events(1)).is_empty());
}

#[test]
fn advertisement_churn_cannot_postpone_fallback() {
    let (mut net, _m, segs) = pair(cfg(), cfg(), 600);
    let b = &mut net.peers[1];
    let digest = segment_digest(&segs[0].chunks);
    let n = segs[0].chunks.len() as u64;
    let r = segs[0].chunks[0].root;
    // Two scripted holders that accept requests and never send data, and
    // alternately announce and withdraw the chunk.
    let mut xs = Vec::new();
    for k in 0..2u8 {
        let x = b.open_session(0, CAP).unwrap();
        b.handle_message(
            x,
            &Msg::Hello {
                version: 1,
                max_recv: CAP as u64,
                nonce: [0xA0 + k; 8],
                manifest: None,
            }
            .encode(),
            0,
        );
        b.handle_message(
            x,
            &Msg::HaveSnapshot {
                digest,
                nchunks: n,
                body: Snapshot::List(vec![0]),
            }
            .encode(),
            0,
        );
        xs.push(x);
    }
    b.want(r, Priority::Urgent, 0).unwrap();
    let mut evs = Vec::new();
    for t in 1..=9u64 {
        let now = t * 1000;
        let (on, off) = if t % 2 == 0 {
            (xs[0], xs[1])
        } else {
            (xs[1], xs[0])
        };
        b.handle_message(
            off,
            &Msg::HaveDelta {
                digest,
                set: vec![],
                clear: vec![0],
            }
            .encode(),
            now,
        );
        b.handle_message(
            on,
            &Msg::HaveDelta {
                digest,
                set: vec![0],
                clear: vec![],
            }
            .encode(),
            now,
        );
        for x in &xs {
            while b.poll_transmit(*x, now).is_some() {}
        }
        if b.poll_timeout().is_some_and(|d| d <= now) {
            b.handle_timeout(now);
        }
        while let Some(e) = b.poll_event() {
            evs.push((now, e));
        }
    }
    let at = evs
        .iter()
        .find(|(_, e)| *e == Event::Unavailable { root: r })
        .map(|(t, _)| *t);
    assert_eq!(at, Some(8000), "{evs:?}");
}
