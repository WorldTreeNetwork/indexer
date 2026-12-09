//! Tracker on real HTTP and UDP sockets. Peer state follows DECISION 7:
//! one entry is (source address, announced port); scrape does not write.

mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, Once, OnceLock};
use std::time::Duration;

use common::*;
use index_format::Entry;
use index_server::testing::{test_key, Fixture};
use index_server::tracker::{
    advance_test_clock, test_membership_apply_waiting, test_pause_membership,
    TEST_MEMBERSHIP_DELAY_MS,
};
use index_server::{start, Config, ExtraCapFull, ReloadOutcome, RunningServer};
use tokio::net::UdpSocket;
use tracing_subscriber::prelude::*;

const ALPHA: [u8; 20] = [1u8; 20];
const BRAVO: [u8; 20] = [2u8; 20];
const MAGIC: u64 = 0x0417_2710_1980;

fn guard_reset() -> Reset {
    Reset
}

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        test_pause_membership(false);
        TEST_MEMBERSHIP_DELAY_MS.store(0, Ordering::SeqCst);
    }
}

async fn lock() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn client_bound(ip: IpAddr) -> reqwest::Client {
    reqwest::Client::builder()
        .local_address(ip)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn trust_loopback(cfg: &mut Config) {
    cfg.tracker.trusted_proxies =
        index_server::client_addr::TrustedProxies::from_cidrs(vec!["127.0.0.1/32"
            .parse()
            .unwrap()]);
}

async fn boot(edit: impl FnOnce(&mut Config)) -> (tempfile::TempDir, Fixture, RunningServer) {
    let dir = tempfile::tempdir().unwrap();
    let records = vec![record("alpha", 1, "Alpha"), record("bravo", 2, "Bravo")];
    let fixture = Fixture::create(dir.path(), test_key(4), CS, 1000, live(records)).unwrap();
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&fixture.dir, fixture.public_key())
    };
    edit(&mut cfg);
    let server = start(cfg).await.unwrap();
    (dir, fixture, server)
}

fn enc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("%{b:02X}")).collect()
}

fn announce_path(hash: &[u8; 20], peer: &[u8; 20], port: u16, extra: &str) -> String {
    // `left` defaults to 1 unless `extra` already sets it (including `left=-1`).
    let left = if extra.contains("left=") {
        ""
    } else {
        "&left=1"
    };
    format!(
        "/announce?info_hash={}&peer_id={}&port={port}&uploaded=0&downloaded=0{left}{extra}",
        enc(hash),
        enc(peer)
    )
}

fn scrape_path(hashes: &[[u8; 20]]) -> String {
    let mut q = String::from("/scrape?");
    for (i, hash) in hashes.iter().enumerate() {
        if i > 0 {
            q.push('&');
        }
        q.push_str("info_hash=");
        q.push_str(&enc(hash));
    }
    q
}

async fn fetch(c: &reqwest::Client, s: &RunningServer, path: &str) -> Vec<u8> {
    let response = c.get(url(s, path)).send().await.unwrap();
    assert_eq!(response.status(), 200, "{path}");
    let content_type = response
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(content_type, "application/octet-stream");
    response.bytes().await.unwrap().to_vec()
}

#[derive(Debug)]
enum B {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<B>),
    Dict(Vec<(Vec<u8>, B)>),
}

fn bdecode(buf: &[u8]) -> B {
    fn rec(buf: &[u8], i: &mut usize) -> B {
        match buf[*i] {
            b'i' => {
                *i += 1;
                let start = *i;
                while buf[*i] != b'e' {
                    *i += 1;
                }
                let n = std::str::from_utf8(&buf[start..*i])
                    .unwrap()
                    .parse()
                    .unwrap();
                *i += 1;
                B::Int(n)
            }
            b'l' => {
                *i += 1;
                let mut items = Vec::new();
                while buf[*i] != b'e' {
                    items.push(rec(buf, i));
                }
                *i += 1;
                B::List(items)
            }
            b'd' => {
                *i += 1;
                let mut items = Vec::new();
                while buf[*i] != b'e' {
                    let B::Bytes(key) = rec(buf, i) else {
                        panic!("dict key")
                    };
                    items.push((key, rec(buf, i)));
                }
                *i += 1;
                B::Dict(items)
            }
            b'0'..=b'9' => {
                let start = *i;
                while buf[*i] != b':' {
                    *i += 1;
                }
                let n: usize = std::str::from_utf8(&buf[start..*i])
                    .unwrap()
                    .parse()
                    .unwrap();
                *i += 1;
                let bytes = buf[*i..*i + n].to_vec();
                *i += n;
                B::Bytes(bytes)
            }
            other => panic!("bencode {other}"),
        }
    }
    let mut i = 0;
    let value = rec(buf, &mut i);
    assert_eq!(i, buf.len(), "trailing bencode");
    value
}

fn top(body: &[u8]) -> Vec<(Vec<u8>, B)> {
    match bdecode(body) {
        B::Dict(items) => items,
        other => panic!("not a dict: {other:?}"),
    }
}

fn lookup<'a>(items: &'a [(Vec<u8>, B)], key: &str) -> Option<&'a B> {
    items
        .iter()
        .find(|(k, _)| k == key.as_bytes())
        .map(|(_, v)| v)
}

fn failure_reason(body: &[u8]) -> Option<String> {
    let items = top(body);
    match lookup(&items, "failure reason")? {
        B::Bytes(bytes) => Some(String::from_utf8(bytes.clone()).unwrap()),
        other => panic!("{other:?}"),
    }
}

fn field_int(body: &[u8], key: &str) -> i64 {
    match lookup(&top(body), key) {
        Some(B::Int(n)) => *n,
        other => panic!("{key} = {other:?} in {}", String::from_utf8_lossy(body)),
    }
}

fn field_bytes(body: &[u8], key: &str) -> Vec<u8> {
    match lookup(&top(body), key) {
        Some(B::Bytes(bytes)) => bytes.clone(),
        other => panic!("{key} = {other:?}"),
    }
}

fn v4_peers(bytes: &[u8]) -> Vec<(Ipv4Addr, u16)> {
    assert_eq!(bytes.len() % 6, 0, "v4 peer list {}", bytes.len());
    bytes
        .chunks(6)
        .map(|chunk| {
            (
                Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]),
                u16::from_be_bytes([chunk[4], chunk[5]]),
            )
        })
        .collect()
}

fn v6_peers(bytes: &[u8]) -> Vec<(Ipv6Addr, u16)> {
    assert_eq!(bytes.len() % 18, 0, "v6 peer list {}", bytes.len());
    bytes
        .chunks(18)
        .map(|chunk| {
            (
                Ipv6Addr::from(<[u8; 16]>::try_from(&chunk[..16]).unwrap()),
                u16::from_be_bytes([chunk[16], chunk[17]]),
            )
        })
        .collect()
}

/// `(complete, downloaded, incomplete)` in bencode key order.
fn scrape_files(body: &[u8]) -> Vec<([u8; 20], i64, i64, i64)> {
    let items = top(body);
    let B::Dict(files) = lookup(&items, "files").unwrap() else {
        panic!("files");
    };
    files
        .iter()
        .map(|(key, value)| {
            let hash = <[u8; 20]>::try_from(key.as_slice()).unwrap();
            let B::Dict(fields) = value else {
                panic!("slot")
            };
            let int = |name: &str| match lookup(fields, name) {
                Some(B::Int(n)) => *n,
                other => panic!("{name} {other:?}"),
            };
            (hash, int("complete"), int("downloaded"), int("incomplete"))
        })
        .collect()
}

fn put_u32(out: &mut Vec<u8>, n: u32) {
    out.extend(n.to_be_bytes());
}

fn put_u64(out: &mut Vec<u8>, n: u64) {
    out.extend(n.to_be_bytes());
}

async fn recv_from(sock: &UdpSocket) -> Vec<u8> {
    let mut buf = [0u8; 2048];
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), sock.recv_from(&mut buf))
        .await
        .expect("udp reply")
        .unwrap();
    buf[..n].to_vec()
}

async fn expect_silence(sock: &UdpSocket) {
    let mut buf = [0u8; 2048];
    let result = tokio::time::timeout(Duration::from_millis(300), sock.recv_from(&mut buf)).await;
    assert!(result.is_err(), "expected no udp reply, got {result:?}");
}

fn udp_error(buf: &[u8]) -> String {
    assert!(buf.len() >= 8 && buf.len() <= 256, "{}", buf.len());
    assert_eq!(u32::from_be_bytes(buf[..4].try_into().unwrap()), 3);
    String::from_utf8_lossy(&buf[8..]).into_owned()
}

async fn udp_connect(sock: &UdpSocket, to: SocketAddr) -> [u8; 8] {
    let mut packet = Vec::new();
    put_u64(&mut packet, MAGIC);
    put_u32(&mut packet, 0);
    put_u32(&mut packet, 0x1111_2222);
    packet.extend(b"trailing");
    sock.send_to(&packet, to).await.unwrap();
    let reply = recv_from(sock).await;
    assert_eq!(reply.len(), 16, "{reply:?}");
    assert_eq!(u32::from_be_bytes(reply[..4].try_into().unwrap()), 0);
    assert_eq!(
        u32::from_be_bytes(reply[4..8].try_into().unwrap()),
        0x1111_2222
    );
    reply[8..16].try_into().unwrap()
}

struct UdpAnnounce {
    hash: [u8; 20],
    peer: [u8; 20],
    downloaded: u64,
    left: u64,
    uploaded: u64,
    event: u32,
    ip_field: u32,
    num_want: i32,
    port: u16,
}

fn udp_announce_packet(id: &[u8; 8], announce: &UdpAnnounce) -> Vec<u8> {
    let mut packet = Vec::with_capacity(98);
    packet.extend(id);
    put_u32(&mut packet, 1);
    put_u32(&mut packet, 0x3333_4444);
    packet.extend(announce.hash);
    packet.extend(announce.peer);
    put_u64(&mut packet, announce.downloaded);
    put_u64(&mut packet, announce.left);
    put_u64(&mut packet, announce.uploaded);
    put_u32(&mut packet, announce.event);
    put_u32(&mut packet, announce.ip_field);
    put_u32(&mut packet, 0x0bad_f00d);
    packet.extend(announce.num_want.to_be_bytes());
    packet.extend(announce.port.to_be_bytes());
    assert_eq!(packet.len(), 98);
    packet
}

async fn udp_announce(
    sock: &UdpSocket,
    to: SocketAddr,
    id: &[u8; 8],
    announce: &UdpAnnounce,
) -> Vec<u8> {
    sock.send_to(&udp_announce_packet(id, announce), to)
        .await
        .unwrap();
    recv_from(sock).await
}

fn udp_peers(reply: &[u8], v4: bool) -> (u32, u32, u32, Vec<(IpAddr, u16)>) {
    assert!(reply.len() <= 1024, "{}", reply.len());
    assert_eq!(
        u32::from_be_bytes(reply[..4].try_into().unwrap()),
        1,
        "{}",
        udp_error(reply)
    );
    let interval = u32::from_be_bytes(reply[8..12].try_into().unwrap());
    let leechers = u32::from_be_bytes(reply[12..16].try_into().unwrap());
    let seeders = u32::from_be_bytes(reply[16..20].try_into().unwrap());
    let stride = if v4 { 6 } else { 18 };
    assert_eq!((reply.len() - 20) % stride, 0);
    let peers = reply[20..]
        .chunks(stride)
        .map(|chunk| {
            let port = u16::from_be_bytes(chunk[chunk.len() - 2..].try_into().unwrap());
            let ip = if v4 {
                IpAddr::V4(Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]))
            } else {
                IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&chunk[..16]).unwrap()))
            };
            (ip, port)
        })
        .collect();
    (interval, leechers, seeders, peers)
}

async fn wait_until(want: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while test_membership_apply_waiting() < want {
        assert!(
            tokio::time::Instant::now() < deadline,
            "apply waiting stalled at {}",
            test_membership_apply_waiting()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn http_peers_scrape_and_stop() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|_| {}).await;
    let c = client();
    let peer_a = [0xAAu8; 20];
    let peer_b = [0xBBu8; 20];

    let first = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 6881, "&event=started"),
    )
    .await;
    assert!(
        failure_reason(&first).is_none(),
        "{}",
        String::from_utf8_lossy(&first)
    );
    assert!(v4_peers(&field_bytes(&first, "peers")).is_empty());
    assert_eq!(field_int(&first, "incomplete"), 1);
    assert_eq!(field_int(&first, "interval"), 1800);
    assert_eq!(field_int(&first, "min interval"), 60);
    assert!(field_bytes(&first, "peers6").is_empty());

    let second = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_b, 6882, "&event=started&left=0&numwant=50"),
    )
    .await;
    let seen = v4_peers(&field_bytes(&second, "peers"));
    assert_eq!(seen, vec![(Ipv4Addr::LOCALHOST, 6881)]);
    assert_eq!(field_int(&second, "complete"), 1);
    assert_eq!(field_int(&second, "incomplete"), 1);

    let again = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 6881, "&event=started&numwant=0"),
    )
    .await;
    assert!(
        field_bytes(&again, "peers").is_empty(),
        "numwant 0 returns nobody"
    );
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA, ALPHA, BRAVO])).await);
    assert_eq!(files.len(), 2, "duplicate hashes collapse, both keys stay");
    assert_eq!(files[0].0, ALPHA);
    assert_eq!(files[1].0, BRAVO);
    assert_eq!((files[0].1, files[0].2, files[0].3), (1, 0, 1));
    assert_eq!((files[1].1, files[1].2, files[1].3), (0, 0, 0));

    let posted = c
        .post(url(
            &server,
            &announce_path(&ALPHA, &peer_b, 6882, "&event=completed&left=0"),
        ))
        .body("info_hash=ignored-body")
        .send()
        .await
        .unwrap();
    assert_eq!(posted.status(), 200);
    let posted = posted.bytes().await.unwrap();
    assert!(failure_reason(&posted).is_none());
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    assert_eq!(files[0].2, 1, "completed increments downloaded");

    test_pause_membership(true);
    let untouched = fetch(&c, &server, &scrape_path(&[ALPHA, BRAVO])).await;
    assert_eq!(
        test_membership_apply_waiting(),
        0,
        "scrape does not look up membership"
    );
    test_pause_membership(false);
    assert_eq!(scrape_files(&untouched)[0].2, 1);

    let stopped = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 6881, "&event=stopped&left=1"),
    )
    .await;
    assert!(failure_reason(&stopped).is_none());
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    assert_eq!(
        (files[0].1, files[0].2, files[0].3),
        (1, 1, 0),
        "stop removes only that entry"
    );

    let dict = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 6881, "&event=started&compact=0&left=1"),
    )
    .await;
    let items = top(&dict);
    let B::List(peers) = lookup(&items, "peers").unwrap() else {
        panic!("dict peers")
    };
    let B::Dict(one) = &peers[0] else {
        panic!("peer dict")
    };
    match lookup(one, "ip") {
        Some(B::Bytes(ip)) => assert_eq!(ip, b"127.0.0.1"),
        other => panic!("{other:?}"),
    }
    assert!(
        lookup(&top(&dict), "peers6").is_none(),
        "dict mode has no peers6"
    );

    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn udp_peers_connection_id_and_ignored_ip_field() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|_| {}).await;
    let to = server.state().tracker_udp_addr().unwrap();
    let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let id_a = udp_connect(&a, to).await;
    let id_b = udp_connect(&b, to).await;

    let mut bogus = id_a;
    bogus[0] ^= 0xff;
    a.send_to(
        &udp_announce_packet(&bogus, &ann(ALPHA, [0xA; 20], 2, 1, 50, 6881, 0x0102_0304)),
        to,
    )
    .await
    .unwrap();
    assert_eq!(udp_error(&recv_from(&a).await), "Connection ID missmatch");

    b.send_to(
        &udp_announce_packet(&id_a, &ann(ALPHA, [0xB; 20], 2, 0, 50, 6882, 0)),
        to,
    )
    .await
    .unwrap();
    assert_eq!(udp_error(&recv_from(&b).await), "Connection ID missmatch");

    let mut magic = Vec::new();
    put_u64(&mut magic, 1);
    put_u32(&mut magic, 0);
    put_u32(&mut magic, 1);
    a.send_to(&magic, to).await.unwrap();
    expect_silence(&a).await;

    let peer_a = [0xA1u8; 20];
    let peer_b = [0xB1u8; 20];
    let reply = udp_announce(
        &a,
        to,
        &id_a,
        &ann(ALPHA, peer_a, 2, 1, 50, 7001, 0x0102_0304),
    )
    .await;
    let (_, leechers, seeders, peers) = udp_peers(&reply, true);
    assert!(peers.is_empty());
    assert_eq!((leechers, seeders), (1, 0));
    let reply = udp_announce(
        &b,
        to,
        &id_b,
        &ann(ALPHA, peer_b, 0, 0, -1, 7002, 0x0506_0708),
    )
    .await;
    let (interval, _, seeders, peers) = udp_peers(&reply, true);
    assert_eq!(interval, 1800);
    assert_eq!(seeders, 1);
    assert_eq!(peers, vec![(IpAddr::V4(Ipv4Addr::LOCALHOST), 7001)]);
    assert!(
        !peers.iter().any(|(_, port)| *port == 0x0506),
        "BEP 15 IP field is not a peer"
    );

    let mut unknown = id_a.to_vec();
    put_u32(&mut unknown, 4);
    put_u32(&mut unknown, 9);
    a.send_to(&unknown, to).await.unwrap();
    assert_eq!(udp_error(&recv_from(&a).await), "invalid request");

    let mut short = id_a.to_vec();
    put_u32(&mut short, 1);
    put_u32(&mut short, 9);
    short.extend([0u8; 10]);
    a.send_to(&short, to).await.unwrap();
    assert_eq!(udp_error(&recv_from(&a).await), "invalid request");

    let mut scrape = id_a.to_vec();
    put_u32(&mut scrape, 2);
    put_u32(&mut scrape, 7);
    scrape.extend(ALPHA);
    scrape.extend(ALPHA);
    scrape.extend(BRAVO);
    a.send_to(&scrape, to).await.unwrap();
    let reply = recv_from(&a).await;
    assert_eq!(u32::from_be_bytes(reply[..4].try_into().unwrap()), 2);
    assert_eq!(reply.len(), 8 + 36);
    let slot = |i: usize| {
        let o = 8 + i * 12;
        (
            u32::from_be_bytes(reply[o..o + 4].try_into().unwrap()),
            u32::from_be_bytes(reply[o + 4..o + 8].try_into().unwrap()),
            u32::from_be_bytes(reply[o + 8..o + 12].try_into().unwrap()),
        )
    };
    assert_eq!(slot(0), slot(1), "udp scrape repeats duplicate hashes");
    assert_eq!(slot(0).0, 1, "seeders");
    assert_eq!(slot(2), (0, 0, 0));

    scrape.truncate(8 + 10);
    a.send_to(&scrape, to).await.unwrap();
    assert_eq!(udp_error(&recv_from(&a).await), "invalid request");

    a.send_to(&vec![0u8; 2049], to).await.unwrap();
    expect_silence(&a).await;

    advance_test_clock(Duration::from_secs(240));
    a.send_to(
        &udp_announce_packet(&id_a, &ann(ALPHA, peer_a, 0, 1, 50, 7001, 0)),
        to,
    )
    .await
    .unwrap();
    assert_eq!(udp_error(&recv_from(&a).await), "Connection ID missmatch");
    let id_new = udp_connect(&a, to).await;
    let reply = udp_announce(&a, to, &id_new, &ann(ALPHA, peer_a, 0, 1, 50, 7001, 0)).await;
    assert_eq!(u32::from_be_bytes(reply[..4].try_into().unwrap()), 1);

    server.shutdown().await.unwrap();
}

fn ann(
    hash: [u8; 20],
    peer: [u8; 20],
    event: u32,
    left: u64,
    num_want: i32,
    port: u16,
    ip_field: u32,
) -> UdpAnnounce {
    UdpAnnounce {
        hash,
        peer,
        downloaded: 0,
        left,
        uploaded: 0,
        event,
        ip_field,
        num_want,
        port,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dual_stack_is_two_entries_and_omits_self() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.udp_addr = "[::1]:0".parse().unwrap();
    })
    .await;
    let c = client();
    let to = server.state().tracker_udp_addr().unwrap();
    assert!(to.ip().is_ipv6(), "{to}");
    let peer = [0xD1u8; 20];
    let other = [0xD2u8; 20];

    let http_a = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer, 6881, "&event=completed&left=0"),
    )
    .await;
    assert!(
        failure_reason(&http_a).is_none(),
        "{}",
        String::from_utf8_lossy(&http_a)
    );

    let sock = UdpSocket::bind("[::1]:0").await.unwrap();
    let id = udp_connect(&sock, to).await;
    let reply = udp_announce(
        &sock,
        to,
        &id,
        &ann(ALPHA, peer, 1, 0, 50, 6882, 0xffff_ffff),
    )
    .await;
    let (_, _, _, peers) = udp_peers(&reply, false);
    assert!(
        peers.is_empty(),
        "udp reply is v6 only and omits the announcer: {peers:?}"
    );

    let seen = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &other, 6883, "&event=started&left=1"),
    )
    .await;
    assert_eq!(
        v4_peers(&field_bytes(&seen, "peers")),
        vec![(Ipv4Addr::LOCALHOST, 6881)]
    );
    assert_eq!(
        v6_peers(&field_bytes(&seen, "peers6")),
        vec![(Ipv6Addr::LOCALHOST, 6882)]
    );
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    assert_eq!((files[0].1, files[0].2, files[0].3), (2, 2, 1));

    let self_view = fetch(&c, &server, &announce_path(&ALPHA, &peer, 6881, "&left=0")).await;
    assert_eq!(
        v4_peers(&field_bytes(&self_view, "peers")),
        vec![(Ipv4Addr::LOCALHOST, 6883)],
        "the announcer sees the other peer and not its own v4 entry"
    );
    assert!(
        v6_peers(&field_bytes(&self_view, "peers6")).is_empty(),
        "the announcer's v6 entry is omitted too"
    );

    let stopped = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer, 6881, "&event=stopped&left=0"),
    )
    .await;
    assert!(failure_reason(&stopped).is_none());
    let seen = fetch(&c, &server, &announce_path(&ALPHA, &other, 6883, "&left=1")).await;
    assert!(
        v4_peers(&field_bytes(&seen, "peers")).is_empty(),
        "stop removed only the v4 entry"
    );
    assert_eq!(
        v6_peers(&field_bytes(&seen, "peers6")),
        vec![(Ipv6Addr::LOCALHOST, 6882)]
    );

    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn downloaded_survives_stop_expiry_and_peer_eviction() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let c = client();
    let peer_a = [0xE1u8; 20];
    let peer_b = [0xE2u8; 20];

    let (_dir, _fixture, server) = boot(|_| {}).await;
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=completed&left=0"),
    )
    .await;
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=completed&left=0"),
    )
    .await;
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    assert_eq!(files[0].2, 2);
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=stopped&left=0"),
    )
    .await;
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    assert_eq!((files[0].1, files[0].2, files[0].3), (0, 2, 0));
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=completed&left=0"),
    )
    .await;
    assert_eq!(
        scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await)[0].2,
        3
    );

    advance_test_clock(Duration::from_secs(3600));
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    assert_eq!(
        (files[0].1, files[0].2, files[0].3),
        (0, 3, 0),
        "expired entries stay out of the counts"
    );
    let other = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_b, 2, "&event=started&left=1"),
    )
    .await;
    assert!(
        v4_peers(&field_bytes(&other, "peers")).is_empty(),
        "announce drops the expired entry"
    );
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| cfg.tracker.max_peers_per_swarm = 1).await;
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=completed&left=0"),
    )
    .await;
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_b, 2, "&event=started&left=1"),
    )
    .await;
    let files = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    assert_eq!(
        (files[0].1, files[0].2, files[0].3),
        (0, 1, 1),
        "peer eviction keeps downloaded"
    );
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=completed&left=0"),
    )
    .await;
    assert_eq!(
        scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await)[0].2,
        2
    );
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| cfg.tracker.max_swarms = 1).await;
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=completed&left=0"),
    )
    .await;
    fetch(
        &c,
        &server,
        &announce_path(&BRAVO, &peer_b, 2, "&event=started&left=1"),
    )
    .await;
    let alpha = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    let bravo = scrape_files(&fetch(&c, &server, &scrape_path(&[BRAVO])).await);
    assert_eq!(
        (alpha[0].1, alpha[0].2, alpha[0].3),
        (0, 0, 0),
        "evicted swarm drops downloaded"
    );
    assert_eq!((bravo[0].1, bravo[0].2, bravo[0].3), (0, 0, 1));
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| cfg.tracker.max_peers_total = 1).await;
    fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &peer_a, 1, "&event=completed&left=0"),
    )
    .await;
    fetch(
        &c,
        &server,
        &announce_path(&BRAVO, &peer_b, 2, "&event=started&left=1"),
    )
    .await;
    let alpha = scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await);
    let bravo = scrape_files(&fetch(&c, &server, &scrape_path(&[BRAVO])).await);
    assert_eq!((alpha[0].1, alpha[0].2, alpha[0].3), (0, 0, 0));
    assert_eq!(bravo[0].3, 1, "the newer swarm keeps the only slot");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn full_ip_cap_refuses_without_evicting() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.max_peers_per_ip = 1;
        trust_loopback(cfg);
    })
    .await;
    let c = client();
    let first = c
        .get(url(
            &server,
            &announce_path(&ALPHA, &[0x11; 20], 6881, "&event=started"),
        ))
        .header("x-forwarded-for", "203.0.113.1")
        .send()
        .await
        .unwrap();
    assert!(failure_reason(&first.bytes().await.unwrap()).is_none());
    let second = c
        .get(url(
            &server,
            &announce_path(&ALPHA, &[0x22; 20], 6882, "&event=started"),
        ))
        .header("x-forwarded-for", "203.0.113.1")
        .send()
        .await
        .unwrap();
    assert_eq!(
        failure_reason(&second.bytes().await.unwrap()).as_deref(),
        Some("retry later")
    );
    let third = c
        .get(url(
            &server,
            &announce_path(&ALPHA, &[0x33; 20], 6883, "&event=started&compact=0"),
        ))
        .header("x-forwarded-for", "203.0.113.2")
        .send()
        .await
        .unwrap();
    let body = third.bytes().await.unwrap();
    let items = top(&body);
    let B::List(peers) = lookup(&items, "peers").unwrap() else {
        panic!("peers")
    };
    assert_eq!(
        peers.len(),
        1,
        "the refused announce did not evict the first"
    );
    let B::Dict(one) = &peers[0] else {
        panic!("dict")
    };
    match lookup(one, "ip") {
        Some(B::Bytes(ip)) => assert_eq!(ip, b"203.0.113.1"),
        other => panic!("{other:?}"),
    }
    match lookup(one, "port") {
        Some(B::Int(port)) => assert_eq!(*port, 6881),
        other => panic!("{other:?}"),
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_requests_fail_before_the_rate_bucket() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|cfg| cfg.tracker.announce_per_sec = 0).await;
    let c = client();
    let path = announce_path(&ALPHA, &[0x44; 20], 1, "&event=started");
    assert_eq!(
        failure_reason(&fetch(&c, &server, &path).await).as_deref(),
        Some("retry later")
    );

    let mut huge = path.clone();
    huge.push_str("&pad=");
    huge.push_str(&"a".repeat(5000));
    assert!(huge.split_once('?').unwrap().1.len() > 4096);
    assert_eq!(
        failure_reason(&fetch(&c, &server, &huge).await).as_deref(),
        Some("invalid request")
    );
    assert_eq!(
        failure_reason(&fetch(&c, &server, &format!("{path}&peer_id={}", enc(&[0x45; 20]))).await)
            .as_deref(),
        Some("invalid request")
    );
    assert_eq!(
        failure_reason(&fetch(&c, &server, "/announce?info_hash=%zz&peer_id=x").await).as_deref(),
        Some("invalid request")
    );
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&ALPHA, &[0x44; 20], 1, "&compact=2")
            )
            .await
        )
        .as_deref(),
        Some("invalid request")
    );
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&ALPHA, &[0x44; 20], 1, "&event=paused")
            )
            .await
        )
        .as_deref(),
        Some("invalid request")
    );
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&ALPHA, &[0x44; 20], 1, "&left=-1")
            )
            .await
        )
        .as_deref(),
        Some("invalid request")
    );

    let (_dir, _fixture, server) = boot(|_| {}).await;
    let ignored = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &[0x46; 20], 9, "&event=started&ip=8.8.8.8"),
    )
    .await;
    assert!(failure_reason(&ignored).is_none());
    let seen = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &[0x47; 20], 10, "&event=started&compact=0"),
    )
    .await;
    let items = top(&seen);
    let B::List(peers) = lookup(&items, "peers").unwrap() else {
        panic!()
    };
    let B::Dict(one) = &peers[0] else { panic!() };
    match lookup(one, "ip") {
        Some(B::Bytes(ip)) => assert_eq!(ip, b"127.0.0.1", "client ip= is ignored"),
        other => panic!("{other:?}"),
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn membership_negative_reload_extra_and_caps() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let c = client();
    let unknown = [0x91u8; 20];

    let (_dir, mut fixture, server) = boot(|_| {}).await;
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&unknown, &[0x01; 20], 1, "&event=started")
            )
            .await
        )
        .as_deref(),
        Some("unregistered torrent")
    );
    test_pause_membership(true);
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&unknown, &[0x01; 20], 1, "&event=started")
            )
            .await
        )
        .as_deref(),
        Some("unregistered torrent")
    );
    assert_eq!(
        test_membership_apply_waiting(),
        0,
        "a fresh negative answer does not look up"
    );
    test_pause_membership(false);

    let stopped = fetch(
        &c,
        &server,
        &announce_path(&ALPHA, &[0x02; 20], 2, "&event=stopped"),
    )
    .await;
    assert!(
        failure_reason(&stopped).is_none(),
        "stopped on a mirrored hash creates nothing"
    );
    assert_eq!(
        scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await)[0],
        (ALPHA, 0, 0, 0)
    );
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&unknown, &[0x02; 20], 2, "&event=stopped")
            )
            .await
        )
        .as_deref(),
        Some("unregistered torrent")
    );

    fetch(
        &c,
        &server,
        &announce_path(&BRAVO, &[0x03; 20], 3, "&event=started"),
    )
    .await;
    fixture
        .append_delta(vec![Entry::Tombstone("bravo".into())])
        .unwrap();
    assert_eq!(
        server.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    );
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&BRAVO, &[0x03; 20], 3, "&event=started")
            )
            .await
        )
        .as_deref(),
        Some("unregistered torrent")
    );

    let fresh = [0x93u8; 20];
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&fresh, &[0x04; 20], 4, "&event=started")
            )
            .await
        )
        .as_deref(),
        Some("unregistered torrent")
    );
    fixture
        .append_delta(vec![Entry::Live(record("fresh", 0x93, "Fresh"))])
        .unwrap();
    assert_eq!(
        server.state().reload().await,
        ReloadOutcome::Adopted { sequence: 3 }
    );
    assert!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&fresh, &[0x04; 20], 4, "&event=started")
            )
            .await
        )
        .is_none(),
        "a hash indexed after a refusal is not stuck"
    );
    server.shutdown().await.unwrap();

    let (_dir, mut fixture, server) = boot(|_| {}).await;
    test_pause_membership(true);
    let path = announce_path(&ALPHA, &[0x05; 20], 5, "&event=started");
    let pending = {
        let c = c.clone();
        let u = url(&server, &path);
        tokio::spawn(async move { c.get(u).send().await.unwrap().bytes().await.unwrap() })
    };
    wait_until(1).await;
    fixture
        .append_delta(vec![Entry::Tombstone("alpha".into())])
        .unwrap();
    assert_eq!(
        server.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    );
    test_pause_membership(false);
    let body = pending.await.unwrap();
    assert_eq!(failure_reason(&body).as_deref(), Some("retry later"));
    test_pause_membership(true);
    let pending = {
        let c = c.clone();
        let u = url(&server, &path);
        tokio::spawn(async move { c.get(u).send().await.unwrap().bytes().await.unwrap() })
    };
    wait_until(1).await;
    test_pause_membership(false);
    let body = pending.await.unwrap();
    assert_eq!(
        failure_reason(&body).as_deref(),
        Some("unregistered torrent")
    );
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.max_extra = 1;
        cfg.index_torrent.enabled = false;
    })
    .await;
    let extra = [0x94u8; 20];
    let another = [0x95u8; 20];
    assert_eq!(server.state().register_tracked_infohash(extra), Ok(()));
    assert_eq!(server.state().register_tracked_infohash(extra), Ok(()));
    assert_eq!(
        server.state().register_tracked_infohash(another),
        Err(ExtraCapFull)
    );
    test_pause_membership(true);
    assert!(failure_reason(
        &fetch(
            &c,
            &server,
            &announce_path(&extra, &[0x06; 20], 6, "&event=started")
        )
        .await
    )
    .is_none());
    assert_eq!(
        test_membership_apply_waiting(),
        0,
        "an extra hash does not look up"
    );
    test_pause_membership(false);
    server.state().unregister_tracked_infohash(&extra);
    test_pause_membership(true);
    let path = announce_path(&extra, &[0x06; 20], 6, "&event=started");
    let pending = {
        let c = c.clone();
        let u = url(&server, &path);
        tokio::spawn(async move { c.get(u).send().await.unwrap().bytes().await.unwrap() })
    };
    wait_until(1).await;
    test_pause_membership(false);
    assert_eq!(
        failure_reason(&pending.await.unwrap()).as_deref(),
        Some("unregistered torrent")
    );

    test_pause_membership(true);
    let path = announce_path(&another, &[0x07; 20], 7, "&event=started");
    let pending = {
        let c = c.clone();
        let u = url(&server, &path);
        tokio::spawn(async move { c.get(u).send().await.unwrap().bytes().await.unwrap() })
    };
    wait_until(1).await;
    assert_eq!(server.state().register_tracked_infohash(another), Ok(()));
    test_pause_membership(false);
    assert_eq!(
        failure_reason(&pending.await.unwrap()).as_deref(),
        Some("retry later")
    );
    test_pause_membership(true);
    assert!(failure_reason(
        &fetch(
            &c,
            &server,
            &announce_path(&another, &[0x07; 20], 7, "&event=started")
        )
        .await
    )
    .is_none());
    assert_eq!(test_membership_apply_waiting(), 0);
    test_pause_membership(false);
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| cfg.tracker.membership_per_sec = 0).await;
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&unknown, &[0x08; 20], 8, "&event=started")
            )
            .await
        )
        .as_deref(),
        Some("retry later"),
        "a closed membership gate does not look the hash up"
    );
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| cfg.tracker.max_peers_total = 0).await;
    assert_eq!(
        failure_reason(
            &fetch(
                &c,
                &server,
                &announce_path(&ALPHA, &[0x08; 20], 8, "&event=started")
            )
            .await
        )
        .as_deref(),
        Some("retry later")
    );
    assert_eq!(
        scrape_files(&fetch(&c, &server, &scrape_path(&[ALPHA])).await)[0],
        (ALPHA, 0, 0, 0)
    );
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|_| {}).await;
    test_pause_membership(true);
    let mut pending = Vec::new();
    for i in 0..8u8 {
        let path = announce_path(
            &[0xA0 + i; 20],
            &[i; 20],
            1000 + u16::from(i),
            "&event=started",
        );
        let c = c.clone();
        let u = url(&server, &path);
        pending.push(tokio::spawn(async move {
            c.get(u).send().await.unwrap().bytes().await.unwrap()
        }));
    }
    wait_until(8).await;
    let ninth = fetch(
        &c,
        &server,
        &announce_path(&[0xAE; 20], &[0x0E; 20], 9, "&event=started"),
    )
    .await;
    assert_eq!(failure_reason(&ninth).as_deref(), Some("retry later"));
    test_pause_membership(false);
    for job in pending {
        assert_eq!(
            failure_reason(&job.await.unwrap()).as_deref(),
            Some("unregistered torrent")
        );
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn udp_v6_reply_stays_within_1024() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.udp_addr = "[::1]:0".parse().unwrap();
        cfg.tracker.max_peers_per_swarm = 51;
        cfg.tracker.max_peers_per_ip = 64;
        cfg.tracker.max_peers_total = 128;
    })
    .await;
    let to = server.state().tracker_udp_addr().unwrap();
    let mut sockets = Vec::new();
    for port in 1..=50u16 {
        let sock = UdpSocket::bind("[::1]:0").await.unwrap();
        let id = udp_connect(&sock, to).await;
        let reply = udp_announce(
            &sock,
            to,
            &id,
            &ann(ALPHA, [port as u8; 20], 2, 1, -1, port, 0),
        )
        .await;
        assert_eq!(
            u32::from_be_bytes(reply[..4].try_into().unwrap()),
            1,
            "{}",
            udp_error(&reply)
        );
        assert!(reply.len() <= 1024);
        sockets.push((sock, id));
    }
    let (sock, id) = &sockets[0];
    let reply = udp_announce(sock, to, id, &ann(ALPHA, [1u8; 20], 0, 1, -1, 1, 0)).await;
    let (_, leechers, _, peers) = udp_peers(&reply, false);
    assert_eq!(
        peers.len(),
        49,
        "the announcer is omitted; num_want -1 means 50"
    );
    assert_eq!(leechers, 50);
    assert!(reply.len() <= 1024);
    assert!(peers
        .iter()
        .all(|(ip, _)| *ip == IpAddr::V6(Ipv6Addr::LOCALHOST)));
    server.shutdown().await.unwrap();
}

static LOGS: Mutex<String> = Mutex::new(String::new());

fn install_logs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let subscriber = tracing_subscriber::registry().with(LogLayer);
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

struct LogLayer;

impl<S> tracing_subscriber::Layer<S> for LogLayer
where
    S: tracing::Subscriber,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut visitor = LogVisitor(String::new());
        event.record(&mut visitor);
        let mut logs = LOGS.lock().unwrap();
        logs.push_str(event.metadata().target());
        logs.push(' ');
        logs.push_str(&visitor.0);
        logs.push('\n');
    }
}

struct LogVisitor(String);

impl tracing::field::Visit for LogVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn magnets_prefer_torznab_and_logs_omit_peer_ips() {
    let _reset = guard_reset();
    let _lock = lock().await;
    install_logs();
    let c = client();

    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.announce_urls = vec!["udp://tracker.example:6969/announce".into()];
        trust_loopback(cfg);
    })
    .await;
    assert!(
        LOGS.lock().unwrap().contains("listening"),
        "log capture missed startup: {}",
        LOGS.lock().unwrap()
    );
    LOGS.lock().unwrap().clear();
    let hidden = "203.0.113.50";
    let response = c
        .get(url(
            &server,
            &announce_path(&ALPHA, &[0x70; 20], 70, "&event=started"),
        ))
        .header("x-forwarded-for", hidden)
        .send()
        .await
        .unwrap();
    assert!(failure_reason(&response.bytes().await.unwrap()).is_none());
    assert!(
        !LOGS.lock().unwrap().contains(hidden),
        "peer ip leaked: {}",
        LOGS.lock().unwrap()
    );
    let seen = c
        .get(url(
            &server,
            &announce_path(&ALPHA, &[0x71; 20], 71, "&event=started&compact=0"),
        ))
        .header("x-forwarded-for", "203.0.113.51")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&seen);
    assert!(text.contains(hidden), "{text}");

    let feed = c
        .get(url(&server, "/api?t=search&q=Alpha"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        feed.contains("tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce"),
        "{feed}"
    );
    assert!(
        feed.contains("tr=http%3A%2F%2Fbt2.archive.org%3A6969%2Fannounce"),
        "{feed}"
    );
    assert!(
        !feed.contains("tracker.example"),
        "announce URL was copied onto an item magnet: {feed}"
    );
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.torznab.trackers = vec!["http://torznab.example/announce".into()];
        cfg.tracker.announce_urls = vec!["udp://tracker.example:6969/announce".into()];
    })
    .await;
    let feed = c
        .get(url(&server, "/api?t=search&q=Alpha"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(feed.contains("torznab.example"), "{feed}");
    assert!(
        feed.contains("tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce"),
        "{feed}"
    );
    assert!(!feed.contains("tracker.example"), "{feed}");
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|_| {}).await;
    let feed = c
        .get(url(&server, "/api?t=search&q=Alpha"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        feed.contains("tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce"),
        "{feed}"
    );
    assert!(
        feed.contains("tr=http%3A%2F%2Fbt2.archive.org%3A6969%2Fannounce"),
        "{feed}"
    );
    server.shutdown().await.unwrap();
}

fn unknown_hash(tag: u8, n: u8) -> [u8; 20] {
    let mut hash = [tag; 20];
    hash[19] = n;
    hash
}

#[tokio::test(flavor = "multi_thread")]
async fn one_http_address_cannot_spend_anothers_first_announce() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.membership_per_sec = 64;
        cfg.tracker.membership_per_source_per_sec = 2;
        cfg.tracker.announce_per_sec = 8192;
    })
    .await;
    let flood = client_bound(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    let other = client_bound(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)));
    let mut unregistered = 0;
    let mut retry = 0;
    for i in 0..8u8 {
        let body = fetch(
            &flood,
            &server,
            &announce_path(
                &unknown_hash(0xE1, i),
                &[i; 20],
                2100 + u16::from(i),
                "&event=started",
            ),
        )
        .await;
        match failure_reason(&body).as_deref() {
            Some("unregistered torrent") => unregistered += 1,
            Some("retry later") => retry += 1,
            other => panic!("flood reply {other:?}: {}", String::from_utf8_lossy(&body)),
        }
    }
    assert_eq!(
        unregistered, 2,
        "the source bucket admits its burst, then stops"
    );
    assert_eq!(
        retry, 6,
        "the excess is retry later after those lookups finish"
    );
    let body = fetch(
        &other,
        &server,
        &announce_path(&ALPHA, &[0xB2; 20], 6881, "&event=started"),
    )
    .await;
    assert!(
        failure_reason(&body).is_none(),
        "the other socket's first mirrored announce: {}",
        String::from_utf8_lossy(&body)
    );
    assert!(field_int(&body, "interval") > 0);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_udp_address_cannot_spend_anothers_first_announce() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.membership_per_sec = 64;
        cfg.tracker.membership_per_source_per_sec = 2;
        cfg.tracker.announce_per_sec = 8192;
        cfg.tracker.udp_addr = "127.0.0.1:0".parse().unwrap();
    })
    .await;
    let to = server.state().tracker_udp_addr().unwrap();
    let flood = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let other = UdpSocket::bind("127.0.0.2:0").await.unwrap();
    let flood_id = udp_connect(&flood, to).await;
    let other_id = udp_connect(&other, to).await;
    let mut unregistered = 0;
    let mut retry = 0;
    for i in 0..8u8 {
        let reply = udp_announce(
            &flood,
            to,
            &flood_id,
            &ann(
                unknown_hash(0xE2, i),
                [0xA0 + i; 20],
                2,
                1,
                0,
                3100 + u16::from(i),
                0,
            ),
        )
        .await;
        let action = u32::from_be_bytes(reply[..4].try_into().unwrap());
        assert_eq!(action, 3, "an unknown hash is not admitted: {reply:?}");
        match udp_error(&reply).as_str() {
            "unregistered torrent" => unregistered += 1,
            "retry later" => retry += 1,
            other => panic!("udp flood reply {other}"),
        }
    }
    assert_eq!(unregistered, 2);
    assert_eq!(retry, 6);
    let reply = udp_announce(
        &other,
        to,
        &other_id,
        &ann(ALPHA, [0xB3; 20], 2, 1, 0, 6882, 0xffff_ffff),
    )
    .await;
    assert_eq!(
        u32::from_be_bytes(reply[..4].try_into().unwrap()),
        1,
        "the other socket's first mirrored announce: {}",
        udp_error(&reply)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn trusted_proxy_splits_membership_and_the_default_does_not() {
    let _reset = guard_reset();
    let _lock = lock().await;
    let same = client();

    let (_dir, _fixture, server) = boot(|cfg| {
        cfg.tracker.membership_per_sec = 64;
        cfg.tracker.membership_per_source_per_sec = 1;
    })
    .await;
    let first = same
        .get(url(
            &server,
            &announce_path(&unknown_hash(0xE3, 1), &[0xC1; 20], 4101, "&event=started"),
        ))
        .header("x-forwarded-for", "203.0.113.10")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(
        failure_reason(&first).as_deref(),
        Some("unregistered torrent")
    );
    let second = same
        .get(url(
            &server,
            &announce_path(&unknown_hash(0xE3, 2), &[0xC2; 20], 4102, "&event=started"),
        ))
        .header("x-forwarded-for", "203.0.113.11")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(
        failure_reason(&second).as_deref(),
        Some("retry later"),
        "with no trusted proxy two forwarded addresses share the socket bucket"
    );
    server.shutdown().await.unwrap();

    let (_dir, _fixture, server) = boot(|cfg| {
        trust_loopback(cfg);
        cfg.tracker.membership_per_sec = 64;
        cfg.tracker.membership_per_source_per_sec = 1;
    })
    .await;
    let first = same
        .get(url(
            &server,
            &announce_path(&unknown_hash(0xE4, 1), &[0xC4; 20], 4104, "&event=started"),
        ))
        .header("x-forwarded-for", "203.0.113.10")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(
        failure_reason(&first).as_deref(),
        Some("unregistered torrent")
    );
    let second = same
        .get(url(
            &server,
            &announce_path(&unknown_hash(0xE4, 2), &[0xC5; 20], 4105, "&event=started"),
        ))
        .header("x-forwarded-for", "203.0.113.11")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(
        failure_reason(&second).as_deref(),
        Some("unregistered torrent"),
        "a trusted proxy gives each resolved client its own bucket"
    );
    let other = client_bound(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)));
    let third = fetch(
        &other,
        &server,
        &announce_path(&unknown_hash(0xE4, 3), &[0xC6; 20], 4106, "&event=started"),
    )
    .await;
    assert_eq!(
        failure_reason(&third).as_deref(),
        Some("unregistered torrent"),
        "an untrusted socket still has its own bucket"
    );
    server.shutdown().await.unwrap();
}
