//! UDP tracker, BEP 15. Replies are at most 1024 bytes. A bad connection id
//! is the misspelled error clients already special-case.

use std::net::{IpAddr, SocketAddr};

use anyhow::Result;
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::connid;
use super::swarm::{AnnounceIn, Event, Family, Outcome};
use super::{now_secs, Runtime};
use crate::state::AppState;

const MAX_IN: usize = 2048;
const MAX_OUT: usize = 1024;
const MISMATCH: &str = "Connection ID missmatch";

pub fn spawn(
    sock: UdpSocket,
    state: AppState,
    mut stop: watch::Receiver<bool>,
    tasks: &mut JoinSet<Result<()>>,
) {
    tasks.spawn(async move {
        let sock = std::sync::Arc::new(sock);
        let mut buf = vec![0u8; MAX_IN + 1];
        loop {
            let rec = tokio::select! {
                _ = stop.wait_for(|s| *s) => return Ok(()),
                rec = sock.recv_from(&mut buf) => rec,
            };
            let (n, src) = rec?;
            if !(16..=MAX_IN).contains(&n) {
                continue;
            }
            if let Some(reply) = handle(&state, &buf[..n], src).await {
                let _ = sock.send_to(&reply, src).await;
            }
        }
    });
}

async fn handle(state: &AppState, pkt: &[u8], src: SocketAddr) -> Option<Vec<u8>> {
    let rt = state.tracker();
    let action = u32::from_be_bytes(pkt[8..12].try_into().ok()?);
    let txn = u32::from_be_bytes(pkt[12..16].try_into().ok()?);
    if action == 0 {
        let magic = u64::from_be_bytes(pkt[..8].try_into().ok()?);
        if magic != 0x0417_2710_1980 {
            return None;
        }
        // Bound to the UDP source, after IPv4-mapped addresses fold to IPv4.
        // Trailing bytes past the 16-byte header are ignored.
        let id = connid::mint(&rt.secret, src, now_secs());
        let mut o = Vec::with_capacity(16);
        put_u32(&mut o, 0);
        put_u32(&mut o, txn);
        o.extend(id);
        return Some(o);
    }
    let presented: [u8; 8] = pkt[..8].try_into().ok()?;
    let ok = connid::accept(&rt.secret, src, &presented, now_secs());
    if !ok {
        return Some(error(txn, MISMATCH));
    }
    match action {
        1 => Some(announce(state, pkt, src, txn).await),
        2 => Some(scrape(rt, pkt, txn)),
        _ => Some(error(txn, "invalid request")),
    }
}

async fn announce(state: &AppState, pkt: &[u8], src: SocketAddr, txn: u32) -> Vec<u8> {
    if pkt.len() < 98 {
        return error(txn, "invalid request");
    }
    let infohash: [u8; 20] = pkt[16..36].try_into().unwrap();
    let peer_id: [u8; 20] = pkt[36..56].try_into().unwrap();
    let downloaded = u64::from_be_bytes(pkt[56..64].try_into().unwrap());
    let left = u64::from_be_bytes(pkt[64..72].try_into().unwrap());
    let uploaded = u64::from_be_bytes(pkt[72..80].try_into().unwrap());
    let event_n = u32::from_be_bytes(pkt[80..84].try_into().unwrap());
    // Bytes 84..92 are the BEP 15 IP field. The registered address is the
    // source of this datagram; that field is ignored, trailing bytes too.
    let num_want = i32::from_be_bytes(pkt[92..96].try_into().unwrap());
    let port = u16::from_be_bytes(pkt[96..98].try_into().unwrap());
    let event = match event_n {
        0 => Event::None,
        1 => Event::Completed,
        2 => Event::Started,
        3 => Event::Stopped,
        _ => return error(txn, "invalid request"),
    };
    if port == 0 {
        return error(txn, "invalid request");
    }
    let ip = super::membership::socket_ip(src);
    let family = if ip.is_ipv4() { Family::V4 } else { Family::V6 };
    let numwant = if num_want < 0 {
        50
    } else {
        (num_want as usize).min(50)
    };
    let input = AnnounceIn {
        infohash,
        peer_id,
        ip,
        port,
        uploaded,
        downloaded,
        left,
        event,
        numwant,
        family,
    };
    match state.tracker().announce(state, input, ip).await {
        Outcome::Failure(reason) => error(txn, reason),
        Outcome::Peers(v) => {
            let mut o = Vec::with_capacity(20 + v.peers.len() * 18);
            put_u32(&mut o, 1);
            put_u32(&mut o, txn);
            put_u32(&mut o, u32::try_from(v.interval).unwrap_or(u32::MAX));
            put_u32(&mut o, v.incomplete);
            put_u32(&mut o, v.complete);
            put_peers(&mut o, &v.peers, ip.is_ipv4());
            debug_assert!(o.len() <= MAX_OUT);
            o
        }
    }
}

fn scrape(rt: &Runtime, pkt: &[u8], txn: u32) -> Vec<u8> {
    let body = &pkt[16..];
    if body.is_empty() || !body.len().is_multiple_of(20) || body.len() / 20 > 74 {
        return error(txn, "invalid request");
    }
    let hashes: Vec<[u8; 20]> = body.chunks(20).map(|c| c.try_into().unwrap()).collect();
    let slots = rt.scrape(&hashes);
    let mut o = Vec::with_capacity(8 + 12 * slots.len());
    put_u32(&mut o, 2);
    put_u32(&mut o, txn);
    for s in slots {
        put_u32(&mut o, s.complete);
        put_u32(&mut o, s.downloaded);
        put_u32(&mut o, s.incomplete);
    }
    o
}

fn error(txn: u32, msg: &str) -> Vec<u8> {
    let bytes = msg.as_bytes();
    let bytes = if bytes.len() > 248 {
        &bytes[..248]
    } else {
        bytes
    };
    let mut o = Vec::with_capacity(8 + bytes.len());
    put_u32(&mut o, 3);
    put_u32(&mut o, txn);
    o.extend(bytes);
    debug_assert!(o.len() <= 256);
    o
}

fn put_u32(o: &mut Vec<u8>, n: u32) {
    o.extend(n.to_be_bytes());
}

fn put_peers(o: &mut Vec<u8>, peers: &[super::swarm::PeerOut], v4: bool) {
    for p in peers {
        let stride = if v4 { 6 } else { 18 };
        if o.len() + stride > MAX_OUT {
            return;
        }
        match (v4, p.ip) {
            (true, IpAddr::V4(ip)) => {
                o.extend(ip.octets());
                o.extend(p.port.to_be_bytes());
            }
            (false, IpAddr::V6(ip)) => {
                o.extend(ip.octets());
                o.extend(p.port.to_be_bytes());
            }
            _ => {}
        }
    }
}
