//! PROXY protocol on the real HTTP listener.

mod common;

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use common::{live, record, url, CS};
use index_server::client_addr::TrustedProxies;
use index_server::testing::{test_key, Fixture};
use index_server::{start, Config, RunningServer};
use tokio::net::TcpStream;

const ALPHA: [u8; 20] = [1u8; 20];

async fn boot(edit: impl FnOnce(&mut Config)) -> (tempfile::TempDir, RunningServer) {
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
    (dir, server)
}

fn trust(cfg: &mut Config, cidrs: &[&str]) {
    cfg.proxy_protocol = true;
    cfg.tracker.trusted_proxies =
        TrustedProxies::from_cidrs(cidrs.iter().map(|s| s.parse().unwrap()).collect());
}

fn enc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("%{b:02X}")).collect()
}

fn announce(hash: &[u8; 20], peer: &[u8; 20], port: u16) -> String {
    format!(
        "/announce?info_hash={}&peer_id={}&port={port}&uploaded=0&downloaded=0&left=1&event=started&compact=0",
        enc(hash),
        enc(peer)
    )
}

fn request(path: &str, extra: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: catalog\r\nConnection: keep-alive\r\n{extra}\r\n")
        .into_bytes()
}

fn v1(src: &str, sport: u16) -> Vec<u8> {
    format!("PROXY TCP4 {src} 192.0.2.1 {sport} 8097\r\n").into_bytes()
}

fn v2_tcp4(src: [u8; 4], sport: u16) -> Vec<u8> {
    let mut addr = Vec::new();
    addr.extend_from_slice(&src);
    addr.extend_from_slice(&[192, 0, 2, 1]);
    addr.extend_from_slice(&sport.to_be_bytes());
    addr.extend_from_slice(&8097u16.to_be_bytes());
    addr.extend_from_slice(&[0x01, 0x00, 0x01, 0x01]);
    let mut out = b"\r\n\r\n\0\r\nQUIT\n".to_vec();
    out.push(0x21);
    out.push(0x11);
    out.extend_from_slice(&u16::try_from(addr.len()).unwrap().to_be_bytes());
    out.extend(addr);
    out
}

fn v2_local() -> Vec<u8> {
    let mut out = b"\r\n\r\n\0\r\nQUIT\n".to_vec();
    out.push(0x20);
    out.push(0x11);
    out.extend_from_slice(&12u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 12]);
    out
}

fn has(body: &[u8], text: &str) -> bool {
    body.windows(text.len()).any(|w| w == text.as_bytes())
}

struct Resp {
    status: u16,
    body: Vec<u8>,
}

struct Conn {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Conn {
    async fn connect(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).await.unwrap();
        stream.set_nodelay(true).unwrap();
        Self {
            stream,
            buf: Vec::new(),
        }
    }

    async fn write_all(&self, mut bytes: &[u8]) -> bool {
        while !bytes.is_empty() {
            if self.stream.writable().await.is_err() {
                return false;
            }
            match self.stream.try_write(bytes) {
                Ok(0) => return false,
                Ok(n) => bytes = &bytes[n..],
                Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                Err(_) => return false,
            }
        }
        true
    }

    async fn fill(&mut self, deadline: Instant) -> bool {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!(
                    "read timeout, have {} bytes: {}",
                    self.buf.len(),
                    String::from_utf8_lossy(&self.buf)
                );
            }
            if tokio::time::timeout(left, self.stream.readable())
                .await
                .is_err()
            {
                panic!(
                    "read timeout, have {} bytes: {}",
                    self.buf.len(),
                    String::from_utf8_lossy(&self.buf)
                );
            }
            let mut tmp = [0u8; 2048];
            match self.stream.try_read(&mut tmp) {
                Ok(0) => return false,
                Ok(n) => {
                    self.buf.extend_from_slice(&tmp[..n]);
                    return true;
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::ConnectionReset
                            | ErrorKind::ConnectionAborted
                            | ErrorKind::BrokenPipe
                    ) =>
                {
                    return false;
                }
                Err(err) => panic!("read: {err}"),
            }
        }
    }

    fn header_end(&self) -> Option<usize> {
        self.buf.windows(4).position(|w| w == b"\r\n\r\n")
    }

    async fn read_response(&mut self) -> Resp {
        let deadline = Instant::now() + Duration::from_secs(3);
        let end = loop {
            if let Some(end) = self.header_end() {
                break end;
            }
            assert!(self.fill(deadline).await, "eof before http headers");
        };
        let header = String::from_utf8_lossy(&self.buf[..end]).into_owned();
        let status: u16 = header.split_whitespace().nth(1).unwrap().parse().unwrap();
        let len = if status == 101 {
            0
        } else {
            header
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .expect("content-length")
        };
        let start = end + 4;
        while self.buf.len() < start + len {
            assert!(self.fill(deadline).await, "eof in body");
        }
        let body = self.buf[start..start + len].to_vec();
        self.buf.drain(..start + len);
        Resp { status, body }
    }

    async fn read_until_eof(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.fill(deadline).await {}
    }

    /// Read whatever arrives, then return. A connection that stays open
    /// does not fail the caller.
    async fn drain_for(&mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match tokio::time::timeout(left, self.stream.readable()).await {
                Err(_) => break,
                Ok(Err(_)) => break,
                Ok(Ok(())) => {
                    let mut tmp = [0u8; 2048];
                    match self.stream.try_read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                        Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                        Err(_) => break,
                    }
                }
            }
        }
    }

    async fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.buf.len() < 2 {
            if !self.fill(deadline).await {
                return None;
            }
        }
        let opcode = self.buf[0] & 0x0f;
        assert_eq!(self.buf[1] & 0x80, 0, "server frame is unmasked");
        let len = (self.buf[1] & 0x7f) as usize;
        assert!(len < 126, "test frames are small");
        while self.buf.len() < 2 + len {
            assert!(self.fill(deadline).await, "eof in websocket frame");
        }
        let payload = self.buf[2..2 + len].to_vec();
        self.buf.drain(..2 + len);
        Some((opcode, payload))
    }
}

async fn refused(addr: SocketAddr, bytes: &[u8]) {
    let mut conn = Conn::connect(addr).await;
    let _ = conn.write_all(bytes).await;
    conn.read_until_eof().await;
    assert!(
        conn.buf.is_empty(),
        "bad header got a response: {}",
        String::from_utf8_lossy(&conn.buf)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn flag_off_ignores_a_prefix_and_still_walks_forwarded_for() {
    let (_dir, server) = boot(|cfg| {
        cfg.tracker.trusted_proxies =
            TrustedProxies::from_cidrs(vec!["127.0.0.1/32".parse().unwrap()]);
    })
    .await;
    let mut prefixed = Conn::connect(server.http_addr()).await;
    let mut bytes = v1("203.0.113.9", 51000);
    bytes.extend(request(
        &announce(&ALPHA, &[0x91; 20], 7100),
        "X-Forwarded-For: 198.51.100.4\r\n",
    ));
    assert!(prefixed.write_all(&bytes).await);
    prefixed.drain_for(Duration::from_millis(500)).await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let stored = client
        .get(url(&server, &announce(&ALPHA, &[0x92; 20], 7101)))
        .header("x-forwarded-for", "203.0.113.7")
        .send()
        .await
        .unwrap();
    assert_eq!(stored.status(), 200);
    assert!(!has(&stored.bytes().await.unwrap(), "failure reason"));
    let seen = client
        .get(url(&server, &announce(&ALPHA, &[0x93; 20], 7102)))
        .header("x-forwarded-for", "203.0.113.8")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(
        has(&seen, "203.0.113.7"),
        "flag off still walks X-Forwarded-For"
    );
    assert!(
        !has(&seen, "203.0.113.9"),
        "flag off stored a PROXY source: {}",
        String::from_utf8_lossy(&seen)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn untrusted_peer_does_not_honour_a_prefix() {
    let (_dir, server) = boot(|cfg| trust(cfg, &["10.0.0.0/8"])).await;
    let addr = server.http_addr();
    let mut bad = Conn::connect(addr).await;
    let mut bytes = v1("203.0.113.9", 51000);
    bytes.extend(request(&announce(&ALPHA, &[0xA1; 20], 7201), ""));
    let _ = bad.write_all(&bytes).await;
    bad.drain_for(Duration::from_millis(500)).await;

    let mut plain = Conn::connect(addr).await;
    assert!(
        plain
            .write_all(&request(
                &announce(&ALPHA, &[0xA2; 20], 7202),
                "X-Forwarded-For: 198.51.100.8\r\n",
            ))
            .await
    );
    let stored = plain.read_response().await;
    assert_eq!(stored.status, 200);
    assert!(
        !has(&stored.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&stored.body)
    );

    let mut watcher = Conn::connect(addr).await;
    assert!(
        watcher
            .write_all(&request(&announce(&ALPHA, &[0xA3; 20], 7203), ""))
            .await
    );
    let seen = watcher.read_response().await;
    assert!(
        has(&seen.body, "127.0.0.1"),
        "socket address: {}",
        String::from_utf8_lossy(&seen.body)
    );
    assert!(!has(&seen.body, "203.0.113.9"));
    assert!(!has(&seen.body, "198.51.100.8"));
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn trusted_bad_header_gets_no_response() {
    let (_dir, server) = boot(|cfg| trust(cfg, &["127.0.0.1/32"])).await;
    let addr = server.http_addr();
    refused(addr, &request(&announce(&ALPHA, &[0xB1; 20], 7301), "")).await;
    let mut long_v1 = b"PROXY ".to_vec();
    long_v1.extend(std::iter::repeat_n(b'x', 101));
    refused(addr, &long_v1).await;
    let mut long_v2 = b"\r\n\r\n\0\r\nQUIT\n".to_vec();
    long_v2.push(0x21);
    long_v2.push(0x11);
    long_v2.extend_from_slice(&2049u16.to_be_bytes());
    refused(addr, &long_v2).await;

    let mut watcher = Conn::connect(addr).await;
    let mut bytes = v1("198.51.100.20", 1);
    bytes.extend(request(&announce(&ALPHA, &[0xB2; 20], 7302), ""));
    assert!(watcher.write_all(&bytes).await);
    let seen = watcher.read_response().await;
    assert!(
        !has(&seen.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&seen.body)
    );
    assert!(
        !has(&seen.body, "7301") && seen.body.windows(4).all(|w| w != b"7301"),
        "a refused header stored a peer: {}",
        String::from_utf8_lossy(&seen.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_source_sticks_for_the_second_request() {
    let (_dir, server) = boot(|cfg| {
        trust(cfg, &["127.0.0.1/32", "203.0.113.9/32"]);
        cfg.tracker.max_peers_per_ip = 1;
    })
    .await;
    let addr = server.http_addr();
    let mut first = Conn::connect(addr).await;
    let mut bytes = v1("203.0.113.9", 51000);
    bytes.extend(request(&announce(&ALPHA, &[0x11; 20], 6881), ""));
    assert!(first.write_all(&bytes).await);
    let opened = first.read_response().await;
    assert_eq!(opened.status, 200);
    assert!(
        !has(&opened.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&opened.body)
    );
    assert!(
        first
            .write_all(&request(
                &announce(&ALPHA, &[0x22; 20], 6882),
                "X-Forwarded-For: 198.51.100.8\r\n",
            ))
            .await
    );
    let second = first.read_response().await;
    assert!(
        has(&second.body, "retry later"),
        "second request left the PROXY source: {}",
        String::from_utf8_lossy(&second.body)
    );

    let mut other = Conn::connect(addr).await;
    let mut bytes = v2_tcp4([203, 0, 113, 10], 51001);
    bytes.extend(request(&announce(&ALPHA, &[0x33; 20], 6883), ""));
    assert!(other.write_all(&bytes).await);
    let opened = other.read_response().await;
    assert!(
        !has(&opened.body, "failure reason"),
        "a second PROXY source: {}",
        String::from_utf8_lossy(&opened.body)
    );

    let mut watcher = Conn::connect(addr).await;
    let mut bytes = v1("198.51.100.20", 9);
    bytes.extend(request(&announce(&ALPHA, &[0x44; 20], 6884), ""));
    assert!(watcher.write_all(&bytes).await);
    let seen = watcher.read_response().await;
    assert!(
        has(&seen.body, "203.0.113.9"),
        "{}",
        String::from_utf8_lossy(&seen.body)
    );
    assert!(
        has(&seen.body, "203.0.113.10"),
        "{}",
        String::from_utf8_lossy(&seen.body)
    );
    assert!(!has(&seen.body, "198.51.100.8"));
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_and_local_ignore_forwarded_for() {
    let (_dir, server) = boot(|cfg| trust(cfg, &["127.0.0.1/32"])).await;
    let addr = server.http_addr();
    let mut local = Conn::connect(addr).await;
    let mut bytes = v2_local();
    bytes.extend(request(
        &announce(&ALPHA, &[0x51; 20], 4101),
        "X-Forwarded-For: 203.0.113.9\r\n",
    ));
    assert!(local.write_all(&bytes).await);
    let opened = local.read_response().await;
    assert!(
        !has(&opened.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&opened.body)
    );

    let mut unknown = Conn::connect(addr).await;
    let mut bytes = b"PROXY UNKNOWN health\r\n".to_vec();
    bytes.extend(request(
        &announce(&ALPHA, &[0x52; 20], 4102),
        "X-Forwarded-For: 203.0.113.8\r\n",
    ));
    assert!(unknown.write_all(&bytes).await);
    let opened = unknown.read_response().await;
    assert!(
        !has(&opened.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&opened.body)
    );

    let mut watcher = Conn::connect(addr).await;
    let mut bytes = v1("198.51.100.30", 9);
    bytes.extend(request(&announce(&ALPHA, &[0x53; 20], 4103), ""));
    assert!(watcher.write_all(&bytes).await);
    let seen = watcher.read_response().await;
    let text = String::from_utf8_lossy(&seen.body);
    assert!(has(&seen.body, "127.0.0.1"), "{text}");
    assert!(text.contains("i4101e") && text.contains("i4102e"), "{text}");
    assert!(!has(&seen.body, "203.0.113.9"), "{text}");
    assert!(!has(&seen.body, "203.0.113.8"), "{text}");
    assert!(!has(&seen.body, "0.0.0.0"), "{text}");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn two_proxy_sources_do_not_share_a_membership_bucket() {
    let (_dir, server) = boot(|cfg| {
        trust(cfg, &["127.0.0.1/32"]);
        cfg.tracker.membership_per_sec = 64;
        cfg.tracker.membership_per_source_per_sec = 1;
    })
    .await;
    let addr = server.http_addr();
    let mut source_a = Conn::connect(addr).await;
    let mut bytes = v1("203.0.113.21", 1);
    bytes.extend(request(&announce(&[0xE5; 20], &[0x61; 20], 8101), ""));
    assert!(source_a.write_all(&bytes).await);
    let first = source_a.read_response().await;
    assert!(
        has(&first.body, "unregistered torrent"),
        "{}",
        String::from_utf8_lossy(&first.body)
    );
    let mut second_hash = [0xE5; 20];
    second_hash[19] = 2;
    assert!(
        source_a
            .write_all(&request(&announce(&second_hash, &[0x62; 20], 8102), ""))
            .await
    );
    let second = source_a.read_response().await;
    assert!(
        has(&second.body, "retry later"),
        "same source spent its bucket: {}",
        String::from_utf8_lossy(&second.body)
    );

    let mut source_b = Conn::connect(addr).await;
    let mut third_hash = [0xE5; 20];
    third_hash[19] = 3;
    let mut bytes = v1("203.0.113.22", 2);
    bytes.extend(request(&announce(&third_hash, &[0x63; 20], 8103), ""));
    assert!(source_b.write_all(&bytes).await);
    let third = source_b.read_response().await;
    assert!(
        has(&third.body, "unregistered torrent"),
        "other source: {}",
        String::from_utf8_lossy(&third.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_trusted_peer_does_not_block_another_announce() {
    let (_dir, server) = boot(|cfg| trust(cfg, &["127.0.0.1/32"])).await;
    let addr = server.http_addr();
    let _stalled = Conn::connect(addr).await;
    let started = Instant::now();
    let mut ready = Conn::connect(addr).await;
    let mut bytes = v1("203.0.113.40", 1);
    bytes.extend(request(&announce(&ALPHA, &[0x71; 20], 8401), ""));
    assert!(ready.write_all(&bytes).await);
    let resp = ready.read_response().await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "stalled header read blocked accept for {:?}",
        started.elapsed()
    );
    assert!(
        !has(&resp.body, "failure reason"),
        "{}",
        String::from_utf8_lossy(&resp.body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn mesh_upgrade_uses_the_proxy_source_for_the_per_ip_cap() {
    let (_dir, server) = boot(|cfg| {
        trust(cfg, &["127.0.0.1/32"]);
        cfg.mesh.per_ip = 1;
    })
    .await;
    let addr = server.http_addr();
    let ws = b"GET /mesh/v1 HTTP/1.1\r\n\
Host: catalog\r\n\
Upgrade: websocket\r\n\
Connection: Upgrade\r\n\
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
Sec-WebSocket-Version: 13\r\n\
\r\n";

    let mut first = Conn::connect(addr).await;
    let mut bytes = v1("203.0.113.9", 1);
    bytes.extend(ws);
    assert!(first.write_all(&bytes).await);
    let opened = first.read_response().await;
    assert_eq!(
        opened.status,
        101,
        "{}",
        String::from_utf8_lossy(&first.buf)
    );
    let (_opcode, payload) = first.frame().await.expect("welcome");
    assert!(
        String::from_utf8_lossy(&payload).contains("welcome"),
        "{}",
        String::from_utf8_lossy(&payload)
    );

    let mut same = Conn::connect(addr).await;
    let mut bytes = v1("203.0.113.9", 2);
    bytes.extend(ws);
    assert!(same.write_all(&bytes).await);
    let opened = same.read_response().await;
    assert_eq!(opened.status, 101);
    match same.frame().await {
        None => {}
        Some((opcode, payload)) => {
            let text = String::from_utf8_lossy(&payload);
            assert!(
                opcode != 1 || !text.contains("welcome"),
                "same PROXY source took a second mesh slot: {text}"
            );
        }
    }

    let mut other = Conn::connect(addr).await;
    let mut bytes = v2_tcp4([203, 0, 113, 10], 3);
    bytes.extend(ws);
    assert!(other.write_all(&bytes).await);
    let opened = other.read_response().await;
    assert_eq!(opened.status, 101);
    let (_opcode, payload) = other.frame().await.expect("other source welcome");
    assert!(String::from_utf8_lossy(&payload).contains("welcome"));
    drop(first);
    server.shutdown().await.unwrap();
}
